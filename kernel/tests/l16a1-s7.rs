use sentropic_bash_kernel::{mem, util};
#[path = "../src/cmd/parts/tar_args.rs"]
mod tar_args;
use mem::{Budget, KChunks, LimitId, MemError};
use tar_args::{Compression, Error, List, Operation, Options, Parsed, Parser, Selection, HELP};

const GRAMMAR: &str = include_str!("../../test/cases/l16a1-s7/22-grammar.snap.json");
const SELECTION: &str = include_str!("../../test/cases/l16a1-s7/23-selection.snap.json");
const FLAGS: &str = include_str!("../../test/cases/l16a1-s7/90-tar-flags.case.json");
type Check<T = ()> = Result<T, &'static str>;

fn budget() -> Check<Budget> {
    Budget::root(LimitId(7), 512 * 1024).map_err(|_| "budget")
}

fn parse(b: &Budget, args: &str, max: u64) -> Result<Option<Options>, Error> {
    parse_words(b, &args.split_ascii_whitespace().collect::<Vec<_>>(), max)
}

fn parse_words(b: &Budget, args: &[&str], max: u64) -> Result<Option<Options>, Error> {
    let mut argv = args.iter().map(|s| util::bytes_in(s.as_bytes(), b))
        .collect::<Result<Vec<_>, _>>()?;
    let mut opts = Options::new(b, max);
    let mut parser = Parser::default();
    for _ in 0..(args.iter().map(|w| w.len() + 1).sum::<usize>() + 1) * 5 {
        match parser.poll(&mut argv, &mut opts, &mut 1)? {
            Parsed::Yield => {}
            Parsed::Ready => return Ok(Some(opts)),
            Parsed::Help => return Ok(None),
        }
    }
    Err(Error::Usage("stalled parser"))
}

fn ready(args: &str) -> Check<Options> {
    parse(&budget()?, args, 20).map_err(|_| "parse")?.ok_or("unexpected help")
}

// These snapshots have only LF escapes in the observed strings.
fn field(snapshot: &str, step: usize, key: &str) -> Check<String> {
    let row = snapshot.split("\"exitCode\": ").nth(step + 1).ok_or("step")?;
    let tail = row.split_once(key).ok_or("field")?.1;
    Ok(tail.split_once('"').ok_or("end")?.0.replace("\\n", "\n"))
}

#[test]
fn grammar_and_help_priority() -> Check {
    let flags = FLAGS.split_once("tar -c ").ok_or("tar")?.1.split_once(" |").ok_or("pipe")?.0;
    for args in ["--help", &["-c ", flags].concat()] {
        if !matches!(parse(&budget()?, args, 0), Ok(None)) { return Err("help priority"); }
    }
    if field(GRAMMAR, 0, "\"stdout\": \"")? != HELP { return Err("help text"); }
    let stderr = |i| field(GRAMMAR, i, "\"stderr\": \"");
    for (step, args) in [(1, ""), (2, "-cf t"), (3, "-xtf t")] {
        let Err(Error::Usage(message)) = parse(&budget()?, args, 1) else { return Err("usage"); };
        if message != stderr(step)? { return Err("diagnostic"); }
    }
    if !matches!(parse(&budget()?, "-Q", 0), Err(Error::Invalid(0, 1)))
        || stderr(4)? != "tar: invalid option -- 'Q'\n"
        || !matches!(parse(&budget()?, "--bad", 0), Err(Error::Unknown(0)))
        || !matches!(parse(&budget()?, "-cf", 0), Err(Error::Missing(b'f'))) {
        return Err("offending argument");
    }
    for (args, op) in [("cf t x", Operation::Create), ("tf t", Operation::List)] {
        let opts = ready(args)?;
        if opts.operation != Some(op) || opts.archive.as_deref() != Some(b"t") {
            return Err("traditional syntax");
        }
    }
    let short = ready("tfv")?;
    if short.archive.as_deref() != Some(b"-v") || short.verbose
        || ready("tfCv t")?.directory.as_deref() != Some(b"-v")
        || !matches!(parse(&budget()?, "tfQ t", 1), Err(Error::Invalid(0, 2)))
        || !matches!(parse(&budget()?, "-t-f t", 1), Err(Error::Unknown(0)))
        || ready("t-f t")?.names.first().map(|s| s.as_slice()) != Some(b"-f") {
        return Err("expanded traditional keys");
    }
    let missing = ready("-cf t missing")?;
    if missing.names.first().map(|n| n.as_slice()) != Some(b"missing") {
        return Err("missing source must reach A18");
    }
    for (step, args) in [(7, "-cJf tx x"), (8, "--zstd -cf tz x")] {
        if ready(args)?.compression.create_error() != Some(stderr(step)?.as_str()) {
            return Err("codec diagnostic");
        }
    }
    Ok(())
}

fn selected(opts: &Options, name: &[u8]) -> Check<bool> {
    let mut cursor = Selection::default();
    if cursor.poll(opts, name, &mut 0).is_some() { return Err("zero fuel"); }
    for _ in 0..10000 {
        if let Some(hit) = cursor.poll(opts, name, &mut 1) { return Ok(hit); }
    }
    Err("stalled predicate")
}

fn listing(opts: &Options, names: &[&str]) -> Check<String> {
    let mut text = String::new();
    for name in names {
        if selected(opts, name.as_bytes())? { text.push_str(name); text.push('\n'); }
    }
    Ok(text)
}

fn load(opts: &mut Options, bytes: &[u8], exclude: bool) -> Result<(), Error> {
    let b = opts.names.budget().clone();
    let mut input = KChunks::new_in(&b);
    input.try_append(bytes)?;
    let mut list = List::new(&b, exclude);
    for _ in 0..=bytes.len().div_ceil(256) {
        if list.poll(&input, opts, &mut 1)? { return Ok(()); }
    }
    Err(Error::Usage("stalled list"))
}

#[test]
fn selection_oracle() -> Check {
    let expected = |i| field(SELECTION, i, "\"stdout\": \"");
    let mut opts = ready("-cf t -T names")?;
    if opts.files_from.first().map(|s| s.as_slice()) != Some(b"names") { return Err("-T"); }
    load(&mut opts, b"x\nd/a\n", false).map_err(|_| "names")?;
    let mut text = Vec::new();
    for name in opts.names.iter() { text.extend_from_slice(name); text.push(b'\n'); }
    if text != expected(0)?.as_bytes() { return Err("list order"); }

    let tree = ["d/", "d/a", "d/b.txt", "d/n/", "d/n/i"];
    if listing(&ready("-cf t --exclude=*.txt d")?, &tree)? != expected(1)? { return Err("glob"); }
    let mut opts = ready("-cf t -X skip d")?;
    if opts.exclude_from.first().map(|s| s.as_slice()) != Some(b"skip") { return Err("-X"); }
    load(&mut opts, b"a\n", true).map_err(|_| "skip")?;
    if listing(&opts, &tree)? != expected(2)? { return Err("basename"); }
    let opts = ready("-cf t -C d a")?;
    if opts.directory.as_deref() != Some(b"d") || opts.names.first().map(|n| n.as_slice())
        != Some(expected(3)?.trim_end().as_bytes()) { return Err("relative to -C"); }
    let pipe = ready("-tf -")?;
    if !pipe.stdio() || !ready("-cf - x")?.stdio() || listing(&pipe, &["x"])? != expected(4)? {
        return Err("stdio");
    }
    Ok(())
}

#[test]
fn selectors_and_forms() -> Check {
    let tree = ["d/", "d/a", "d/b.txt", "d/n/", "d/n/i", "dog", "x"];
    for (args, expected) in [
        ("tf t d", "d/\nd/a\nd/b.txt\nd/n/\nd/n/i\n"),
        ("-tf t d/n/", "d/n/\n"),
        ("--list --file=t nope", ""),
        ("-tft *.txt", ""),
        ("-tf t --wildcards *.txt", "d/b.txt\n"),
        ("-xOf t --wildcards d/? d/n/i --exclude=n", "d/a\nd/n/\nd/n/i\n"),
        ("-tf t --exclude=*.txt", "d/\nd/a\nd/n/\nd/n/i\ndog\nx\n"),
    ] {
        if listing(&ready(args)?, &tree)? != expected { return Err("selector mismatch"); }
    }
    let opts = ready("xfvOmkpPC t out --strip=1")?;
    if opts.strip != 1 || !opts.verbose || !opts.keep || !opts.stdout || !opts.touch
        || !opts.preserve || opts.directory.as_deref() != Some(b"out")
        || opts.archive.as_deref() != Some(b"t") { return Err("traditional bundle"); }
    if ready("-czf - x")?.compression != Compression::Gzip
        || ready("--create --bzip2 --file t x")?.compression != Compression::Bzip2
        || !ready("-caf x.tgz x")?.auto
        || ready("-rf t d/a")?.operation != Some(Operation::Append)
        || ready("--update -f t x")?.operation != Some(Operation::Update) {
        return Err("operation or compression");
    }
    Ok(())
}

#[test]
fn limits_and_resumption() -> Check {
    let b = budget()?;
    let mut opts = parse(&b, "-tf t -T list", 2).map_err(|_| "parse")?.ok_or("help")?;
    load(&mut opts, b"\na\r\nb", false).map_err(|_| "exact cap")?;
    if listing(&opts, &["a", "b", "c"])? != "a\nb\n"
        || !matches!(load(&mut opts, b"c\n", false), Err(Error::Entries))
        || !matches!(parse(&b, "-cf t a b", 1), Err(Error::Entries))
        || !matches!(load(&mut opts, b"a\0b", true), Err(Error::Usage(_)))
        || !matches!(parse(&b, "-cf t a\0b", 2), Err(Error::Usage(_)))
        || selected(&opts, b"a/\0b")? { return Err("entry limits or NUL"); }
    let small = Budget::root(LimitId(8), 1).map_err(|_| "small budget")?;
    let mut limited = Options::new(&small, 2);
    let word = |v: &[u8]| util::bytes_in(v, &b).map_err(|_| "argv");
    let mut args = [word(b"-t")?, word(b"x")?];
    if !matches!(Parser::default().poll(&mut args, &mut limited, &mut 20),
        Err(Error::Memory(MemError::Limit(LimitId(8))))) { return Err("allocation"); }

    let long = "a".repeat(600);
    let opts = ready(&["-t --exclude=", &long].concat())?;
    if selected(&opts, long.as_bytes())? { return Err("attached argument"); }
    let mut opts = ready("-cf t -T names")?;
    if opts.check_sources().is_ok() { return Err("empty list"); }
    load(&mut opts, long.as_bytes(), false).map_err(|_| "long line")?;
    if opts.check_sources().is_err() || opts.names.first().map(|n| n.as_slice())
        != Some(long.as_bytes()) { return Err("line across polls"); }
    Ok(())
}

#[test]
fn cancellation_releases_partial_line() -> Check {
    let b = budget()?;
    let mut opts = Options::new(&b, 1);
    let mut bytes = KChunks::new_in(&b);
    bytes.try_append(&[b'x'; 512]).map_err(|_| "input")?;
    let before = b.used();
    {
        let mut list = List::new(&b, false);
        if !matches!(list.poll(&bytes, &mut opts, &mut 0), Ok(false)) || b.used() != before
            || !matches!(list.poll(&bytes, &mut opts, &mut 1), Ok(false)) || b.used() <= before {
            return Err("list suspension");
        }
    }
    if b.used() != before || !opts.names.is_empty() { return Err("partial name or leak"); }
    load(&mut opts, b"d/\xff\n", false).map_err(|_| "binary list")?;
    if !selected(&opts, b"d/\xff")? || selected(&opts, b"d/x")? { return Err("binary name"); }
    Ok(())
}

#[test]
fn compression_conflicts_and_stdio() -> Check {
    let b = budget()?;
    for args in ["-czjf t x", "-cjJf t x", "-cJz", "-cz --zstd", "-tj --zstd", "--xz --zstd -x"] {
        if !matches!(parse(&b, args, 1), Err(Error::Usage(
            "tar: You may not specify more than one compression option\n"))) { return Err("codec conflict"); }
    }
    for args in ["-czzf t x", "-cz --gzip x", "-cazf t x", "--get --gunzip --preserve-permissions"] {
        if ready(args)?.compression != Compression::Gzip { return Err("compatible flags"); }
    }
    if !matches!(parse(&b, "-czjQ", 1), Err(Error::Invalid(0, 4)))
        || !matches!(parse(&b, "-ct -f", 1), Err(Error::Missing(b'f')))
        || !matches!(parse(&b, "-czj --help", 1), Ok(None)) { return Err("error precedence"); }
    for args in [&["-cf", "", "x"][..], &["--file=", "-c", "x"], &["-tf", ""]] {
        if !parse_words(&b, args, 1).map_err(|_| "empty file")?.ok_or("help")?.stdio() {
            return Err("empty archive must use stdio");
        }
    }
    Ok(())
}

#[test]
fn strip_decimal_prefix_and_errors() -> Check {
    let b = budget()?;
    for (v, expected) in [("+1", 1), (" 1", 1), ("1x", 1), ("1.5", 1), ("0x10", 0), ("-0", 0),
        ("\u{a0}2", 2), ("18446744073709551616", u64::MAX), ("99999999999999999999999", u64::MAX),
        (&["0".repeat(600), "1".into()].concat(), 1)] {
        let word = ["--strip=", v].concat();
        let opts = parse_words(&b, &["-xOf", "t", &word], 1).map_err(|_| "strip")?.ok_or("help")?;
        if opts.strip != expected { return Err("decimal prefix"); }
    }
    for v in ["", "abc", "-1", "+-1", " -2x"] {
        let word = ["--strip=", v].concat();
        let Err(Error::Strip(prefix, value, suffix)) = parse_words(&b, &["-t", &word], 1)
            else { return Err("invalid strip accepted"); };
        if prefix != "tar: invalid number for --strip: '" || value.as_slice() != v.as_bytes()
            || suffix != "'\n" { return Err("strip diagnostic"); }
    }
    if ready("-t --strip-components=2")?.strip != 2
        || !matches!(parse(&b, "-t --strip 1", 1), Err(Error::Unknown(1))) { return Err("strip syntax"); }
    Ok(())
}

#[test]
fn component_filters() -> Check {
    let tree = ["d/", "d/a", "d/b.txt", "d/n/", "d/n/i", "d/n/i.txt", "x", "dog"];
    for (args, expected) in [
        ("--wildcards d/*.txt", "d/b.txt\n"), ("--wildcards d*.txt", ""),
        ("--wildcards */b.txt", "d/b.txt\n"), ("--wildcards d?b.txt", "d/b.txt\n"),
        ("--wildcards d/*", "d/\nd/a\nd/b.txt\nd/n/\n"), ("--wildcards */n", "d/n/\n"),
        ("--wildcards n", "d/n/\n"), ("--wildcards i.txt", "d/n/i.txt\n"),
        ("--wildcards d/n", "d/n/\nd/n/i\nd/n/i.txt\n"),
        ("--wildcards *?*?i", "d/n/i\n"), ("--wildcards **/*.txt", "d/b.txt\nd/n/i.txt\n"),
        ("--exclude=d/*.txt", "d/\nd/a\nd/n/\nd/n/i\nd/n/i.txt\nx\ndog\n"),
        ("--exclude=n", "d/\nd/a\nd/b.txt\nd/n/\nd/n/i\nd/n/i.txt\nx\ndog\n"),
        ("--exclude=d/*", "x\ndog\n"), ("--exclude=*/n", "d/\nd/a\nd/b.txt\nx\ndog\n"),
    ] {
        if listing(&ready(&["-tf t ", args].concat())?, &tree)? != expected { return Err(args); }
    }
    Ok(())
}

#[test]
fn list_arguments_and_limits() -> Check {
    let b = budget()?;
    let mut opts = parse(&b, "-t -T a -X b -Tc --exclude-from=d", 2)
        .map_err(|_| "parse lists")?.ok_or("help")?;
    if opts.files_from.len() != 1 || opts.exclude_from.len() != 1
        || opts.files_from.first().map(|s| s.as_slice()) != Some(b"c")
        || opts.exclude_from.first().map(|s| s.as_slice()) != Some(b"d") { return Err("last list"); }
    load(&mut opts, b" x \t\r\n #ignored\n  d/a \n", false).map_err(|_| "names")?;
    load(&mut opts, b" a \n y\n", true).map_err(|_| "excludes")?;
    if listing(&opts, &["x", "d/a", "dog"])? != "x\n"
        || !matches!(load(&mut opts, b"z", true), Err(Error::Entries))
        || !ready("-t -T a --files-from=")?.files_from.is_empty()
        || !matches!(parse(&b, "-t -", 1), Err(Error::Invalid(1, 1)))
        || !matches!(parse(&b, "-t --exclude", 1), Err(Error::Usage(
            "tar: option '--exclude' requires an argument\n"))) { return Err("list semantics"); }
    Ok(())
}
