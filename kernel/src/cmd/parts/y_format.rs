//! L15b-1 §4.1. Adapters exchange roots in one invocation's jq arena.
use crate::cmd::jq_core::{json, Meter, QueryFail, Value, Values};
use crate::cmd::support;
use crate::fiber::BYTE_CHUNK;
use crate::limits::Resolved;
use crate::mem::{KBytes, KChunks};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Format {
    #[default]
    Yaml,
    Json,
    Xml,
    Toml,
    Ini,
    Csv,
}

impl Format {
    fn parse(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"yaml" => Self::Yaml,
            b"json" => Self::Json,
            b"xml" => Self::Xml,
            b"toml" => Self::Toml,
            b"ini" => Self::Ini,
            b"csv" => Self::Csv,
            _ => return None,
        })
    }

    // Inspect only the longest possible suffix, even for a very long path.
    fn infer(path: &[u8]) -> Self {
        let tail = path.get(path.len().saturating_sub(5)..).unwrap_or_default();
        let Some(dot) = tail.iter().rposition(|&b| b == b'.') else { return Self::Yaml };
        let ext = tail.get(dot + 1..).unwrap_or_default();
        let mut lower = [0; 4];
        for (slot, b) in lower.iter_mut().zip(ext) { *slot = b.to_ascii_lowercase(); }
        match lower.get(..ext.len()) {
            Some(b"tsv") => Self::Csv,
            Some(name) => Self::parse(name).unwrap_or_default(),
            None => Self::Yaml,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Flags {
    pub inplace: bool,
    pub raw: bool,
    pub compact: bool,
    pub exit_status: bool,
    pub slurp: bool,
    pub null_input: bool,
    pub join: bool,
    pub front_matter: bool,
    pub pretty: bool,
}

/// Views into the frame's argv. Only the scanner's offsets survive a yield.
pub(crate) struct Options<'a> {
    pub input: Format,
    pub output: Format,
    pub indent: u8,
    pub flags: Flags,
    pub xml_attribute_prefix: &'a [u8],
    pub xml_content_name: &'a [u8],
    pub csv_delimiter: Option<&'a [u8]>,
    pub csv_header: bool,
    pub filter: &'a [u8],
    pub file: Option<&'a [u8]>,
    /// A sole dash selects stdin. With more file operands it is a literal path.
    pub read_stdin: bool,
}

/// Shared across documents. Reserve rows and cells before inserting any fields.
pub(crate) struct Csv {
    rows: u64,
    cells: u64,
    max_rows: u64,
    max_cells: u64,
}

impl Csv {
    pub(crate) fn new(limits: &Resolved) -> Self {
        let limit = |name| crate::limits::index_of(name)
            .and_then(|i| limits.vals.get(i)).copied().unwrap_or(0);
        Self { rows: 0, cells: 0, max_rows: limit("maxCsvRows"), max_cells: limit("maxCsvCells") }
    }
}

pub(crate) struct Doc<'a> {
    pub options: &'a Options<'a>,
    pub values: &'a mut Values,
    pub meter: &'a mut Meter,
    pub csv: &'a mut Csv,
}

pub(crate) type Read = fn(&[u8], &mut Doc<'_>) -> Result<Value, QueryFail>;
pub(crate) type Write = fn(Value, &mut Doc<'_>, &mut KChunks) -> Result<(), QueryFail>;

impl Doc<'_> {
    pub(crate) fn csv_row(&mut self) -> Result<(), QueryFail> {
        if self.csv.rows >= self.csv.max_rows {
            return Err(QueryFail::Fail(support::build_limit(self.values.budget(), b"yq",
                b"CSV row", self.csv.max_rows, false, "maxCsvRows", false)));
        }
        self.csv.rows += 1;
        Ok(())
    }

    pub(crate) fn csv_cells(&mut self, count: u64) -> Result<(), QueryFail> {
        if count > self.csv.max_cells.saturating_sub(self.csv.cells) {
            return Err(QueryFail::Fail(support::build_limit(self.values.budget(), b"yq",
                b"CSV cell", self.csv.max_cells, false, "maxCsvCells", false)));
        }
        self.csv.cells += count;
        Ok(())
    }

    /// The command chooses the dispatcher. An inactive group must fail explicitly.
    pub(crate) fn unsupported(&mut self) -> QueryFail {
        let detail = b"unsupported format";
        if let Err(fail) = self.meter.charge(detail.len() as u64)
            .and_then(|_| self.meter.string(detail.len() as u64)) {
            return fail;
        }
        json::build(self.values.budget(), |parts| parts.bytes(detail))
    }
}

type Loc = (usize, usize);

#[derive(Default)]
pub(crate) struct Scanner {
    help_at: usize,
    arg: usize,
    short: usize,
    filter: Option<Loc>,
    file: Option<Loc>,
    extra_file: bool,
    no_csv_header: bool,
    input: Option<Format>,
    output: Format,
    indent: Option<u8>,
    // Location of the original argument and digit offset, for long runs of zeros.
    digits: Option<(Loc, usize)>,
    flags: Flags,
    prefix: Option<Loc>,
    content: Option<Loc>,
    delimiter: Option<Loc>,
}

pub(crate) enum Scan<'a> {
    Yield,
    Help,
    Ready(Options<'a>),
    /// Status and borrowed stderr fragments for the command frame.
    Error(i32, [&'a [u8]; 3]),
}

impl Scanner {
    fn finish<'a>(&self, args: &'a [KBytes]) -> Scan<'a> {
        let at = |loc| support::slice_loc(args, Some(loc));
        let file = self.file.map(at);
        if self.flags.inplace && matches!(file, None | Some(b"-")) {
            return Scan::Error(1, [b"yq: -i/--inplace requires a file argument\n", b"", b""]);
        }
        Scan::Ready(Options {
            input: self.input.unwrap_or_else(|| Format::infer(file.unwrap_or_default())),
            output: self.output,
            indent: self.indent.unwrap_or(2),
            flags: self.flags,
            xml_attribute_prefix: self.prefix.map(at).unwrap_or(b"+@"),
            xml_content_name: self.content.map(at).unwrap_or(b"+content"),
            csv_delimiter: self.delimiter.map(at),
            csv_header: !self.no_csv_header,
            filter: self.filter.map(at).unwrap_or(b"."),
            file,
            read_stdin: !self.flags.null_input && (file.is_none() || (file == Some(b"-") && !self.extra_file)),
        })
    }

    fn switch(&mut self, key: &[u8]) -> bool {
        let slot = match key {
            b"i" | b"--inplace" => &mut self.flags.inplace,
            b"r" | b"--raw-output" => &mut self.flags.raw,
            b"c" | b"--compact" => &mut self.flags.compact,
            b"e" | b"--exit-status" => &mut self.flags.exit_status,
            b"s" | b"--slurp" => &mut self.flags.slurp,
            b"n" | b"--null-input" => &mut self.flags.null_input,
            b"j" | b"--join-output" => &mut self.flags.join,
            b"f" | b"--front-matter" => &mut self.flags.front_matter,
            b"P" | b"--prettyPrint" => &mut self.flags.pretty,
            b"--csv-header" | b"--no-csv-header" => {
                self.no_csv_header = key == b"--no-csv-header";
                return true;
            }
            _ => return false,
        };
        *slot = true;
        true
    }

    fn unrecognized(word: &[u8]) -> Scan<'_> {
        Scan::Error(1, [b"yq: unrecognized option '", word, b"'\n"])
    }

    fn value<'a>(&mut self, index: usize, word: &'a [u8], args: &'a [KBytes]) -> Option<Scan<'a>> {
        // Bound the search by the longest key. Only formats and indent can consume another word.
        let eq = word.iter().take(b"--xml-attribute-prefix=".len()).position(|&b| b == b'=');
        let key = eq.and_then(|n| word.get(..n)).unwrap_or(word);
        let loc = eq.map_or((self.arg, 0), |n| (index, n + 1));
        match key {
            b"-p" | b"--input-format" | b"-o" | b"--output-format" => {
                let raw = args.get(loc.0).and_then(|arg| arg.get(loc.1..)).unwrap_or(b"undefined");
                let Some(format) = Format::parse(raw) else {
                    let prefix: &[u8] = match word {
                        b"-p" => b"yq: invalid option -- 'p ",
                        b"-o" => b"yq: invalid option -- 'o ",
                        b"--input-format" => b"yq: unrecognized option '--input-format ",
                        b"--output-format" => b"yq: unrecognized option '--output-format ",
                        _ => return Some(Self::unrecognized(word)),
                    };
                    return Some(Scan::Error(1, [prefix, raw, b"'\n"]));
                };
                if matches!(key, b"-p" | b"--input-format") { self.input = Some(format); }
                else { self.output = format; }
            }
            b"-I" | b"--indent" => self.digits = Some((loc, 0)),
            b"--xml-attribute-prefix" if eq.is_some() => self.prefix = Some(loc),
            b"--xml-content-name" if eq.is_some() => self.content = Some(loc),
            b"--csv-delimiter" if eq.is_some() => self.delimiter = Some(loc),
            _ => return Some(Self::unrecognized(word)),
        }
        if eq.is_none() { self.arg += 1; }
        None
    }

    fn indent_step<'a>(&mut self, args: &'a [KBytes], loc: Loc, pos: usize) -> Option<Scan<'a>> {
        let raw = support::slice_loc(args, Some(loc));
        let invalid = || Scan::Error(2, [b"yq: invalid indent '", raw, b"' (expected integer 0..32)\n"]);
        let tail = raw.get(pos..).unwrap_or_default();
        // Only two significant digits can fit. Leave those for the final chunk.
        if tail.len() > BYTE_CHUNK {
            if tail.iter().take(BYTE_CHUNK - 2).any(|&b| b != b'0') { return Some(invalid()); }
            self.digits = Some((loc, pos + (BYTE_CHUNK - 2)));
        } else {
            let Some(n @ 0..=32) = crate::util::parse_u64(tail) else { return Some(invalid()) };
            self.indent = Some(n as u8);
            self.digits = None;
        }
        None
    }
}

impl Scanner {
    /// Pass argv without the command name, and || ctx.should_yield() from the frame.
    pub(crate) fn poll<'a>(&mut self, args: &'a [KBytes], meter: &mut Meter,
        mut should_yield: impl FnMut() -> bool) -> Result<Scan<'a>, QueryFail> {
        // Help wins even over a preceding malformed option (90-yq-flags).
        while self.help_at < args.len() {
            if should_yield() { return Ok(Scan::Yield); }
            meter.charge(1)?;
            let end = self.help_at.saturating_add(32).min(args.len());
            if support::wants_help(args.get(self.help_at..end).unwrap_or_default()) {
                return Ok(Scan::Help);
            }
            self.help_at = end;
        }
        while self.digits.is_some() || self.arg < args.len() {
            if should_yield() { return Ok(Scan::Yield); }
            meter.charge(1)?;
            if let Some((loc, pos)) = self.digits {
                if let Some(error) = self.indent_step(args, loc, pos) { return Ok(error); }
                continue;
            }
            let index = self.arg;
            let Some(word) = args.get(index).map(KBytes::as_slice) else { break };
            self.arg += 1;
            if word == b"-" || !word.starts_with(b"-") {
                // A dash is always a file operand, even before the filter.
                if word != b"-" && self.filter.is_none() {
                    self.filter = Some((index, 0));
                } else if self.file.is_none() {
                    self.file = Some((index, 0));
                } else {
                    self.extra_file = true;
                }
            } else if word.starts_with(b"--") || matches!(word, b"-p" | b"-o" | b"-I") {
                if self.switch(word) { continue; }
                if let Some(error) = self.value(index, word, args) { return Ok(error); }
            } else if let Some(error) = self.bundle(index, word) {
                return Ok(error);
            }
        }
        Ok(self.finish(args))
    }

    fn bundle<'a>(&mut self, index: usize, word: &'a [u8]) -> Option<Scan<'a>> {
        let start = self.short.max(1);
        self.short = 0;
        let end = start.saturating_add(BYTE_CHUNK).min(word.len());
        for i in start..end {
            let key = word.get(i..i + 1)?;
            if self.switch(key) { continue; }
            if key == b"-" { return Some(Self::unrecognized(b"--")); }
            let rest = word.get(i..i.saturating_add(4).min(word.len()))?;
            let opt = rest.get(..support::utf8::next_char_len(rest))?;
            return Some(Scan::Error(1, [b"yq: invalid option -- '", opt, b"'\n"]));
        }
        if end < word.len() {
            self.arg = index;
            self.short = end;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::jq_core::{Caps, JsonMode, Next, Reader};
    use crate::fiber::Fail;
    use crate::mem::{Budget, LimitId};
    use crate::util::bytes_in;

    type Test<T = ()> = Result<T, &'static str>;

    fn budget() -> Test<Budget> {
        crate::mem::testing::reset(1 << 30);
        Budget::root(LimitId(40), 1 << 40).map_err(|_| "root budget")
    }

    fn meter(budget: &Budget) -> Meter {
        Meter::new(Caps::of_limits(&Resolved::of_profile(0)), budget)
    }

    fn argv(words: &[&[u8]], budget: &Budget) -> Test<Vec<KBytes>> {
        words.iter().map(|w| bytes_in(w, budget).map_err(|_| "argument")).collect()
    }

    // Give each poll one tick. A stuck cursor fails the test instead of spinning.
    fn scan<'a>(args: &'a [KBytes], meter: &mut Meter) -> Test<Scan<'a>> {
        let mut scanner = Scanner::default();
        for _ in 0..100 {
            let mut spent = false;
            let result = scanner.poll(args, meter, || core::mem::replace(&mut spent, true));
            match result {
                Ok(Scan::Yield) => continue,
                Ok(result) => return Ok(result),
                Err(_) => return Err("unexpected scan failure"),
            }
        }
        Err("scanner failed to advance")
    }

    fn field(values: &mut Values, root: Value, name: &[u8]) -> Test<Value> {
        let Value::Object(object) = root else { return Err("expected object") };
        let key = values.try_text(name, name.len() as u32).map_err(|_| "key")?;
        values.object_get(object, key).ok_or("missing field")
    }

    fn text<'a>(values: &'a mut Values, root: Value, name: &[u8]) -> Test<&'a [u8]> {
        let Value::Text(id) = field(values, root, name)? else { return Err("expected text") };
        Ok(values.text(id))
    }

    fn steps(src: &[u8], values: &mut Values, meter: &mut Meter) -> Test<Vec<Value>> {
        let mut reader = Reader::new(src, JsonMode::Single, values.budget()).map_err(|_| "reader")?;
        let Ok(Next::Item(root)) = reader.next(values, meter) else { return Err("fixture") };
        let Value::Array(id) = field(values, root, b"steps")? else { return Err("steps") };
        Ok(values.array(id).to_vec())
    }

    enum Case { Formats, Auto, Errors, Operands, Labels }

    fn replay(case: &[u8], snapshot: &[u8], group: Case) -> Test {
        use Format::*;
        let budget = budget()?;
        let mut values = Values::new_in(&budget);
        let mut meter = meter(&budget);
        let inputs = steps(case, &mut values, &mut meter)?;
        let expected = steps(snapshot, &mut values, &mut meter)?;
        if inputs.len() != expected.len() { return Err("step count"); }
        for (i, (step, snap)) in inputs.into_iter().zip(expected).enumerate() {
            // Quoted fixture arguments contain no spaces.
            let script = text(&mut values, step, b"script")?.strip_prefix(b"yq ").ok_or("command")?;
            let words: Vec<_> = script.split(|&b| b == b' ').map(|w| {
                w.strip_prefix(b"'").and_then(|s| s.strip_suffix(b"'")).unwrap_or(w)
            }).collect();
            let args = argv(&words, &budget)?;
            let status = field(&mut values, snap, b"exitCode")?;
            match scan(&args, &mut meter)? {
                Scan::Error(code, parts) => {
                    if status != Value::Num(f64::from(code)) || parts.concat() != text(&mut values, snap, b"stderr")? {
                        return Err("usage diagnostic");
                    }
                }
                Scan::Help if status == Value::Num(0.0) && text(&mut values, snap, b"stdout")?.starts_with(b"yq - ") => {}
                Scan::Ready(o) => {
                    let missing = matches!(group, Case::Formats) && i == 6;
                    if status != Value::Num(if missing { 2.0 } else { 0.0 }) { return Err("expected usage error"); }
                    let defaults = o.indent == 2 && o.xml_attribute_prefix == b"+@" && o.xml_content_name == b"+content"
                        && o.csv_header && o.csv_delimiter.is_none();
                    let valid = match group {
                        Case::Errors => false,
                        Case::Formats => defaults && o.input == Yaml && match i {
                            6 => o.output == Json && o.file == Some(b"nope"),
                            7 => o.flags.null_input && o.output == Yaml && o.filter == b".",
                            8 => o.flags.null_input && o.output == Json && o.flags.compact && o.filter == b"[1,2]",
                            _ => false,
                        },
                        Case::Auto => defaults && [Json, Csv, Ini, Toml, Xml, Csv, Yaml].get(i) == Some(&o.input)
                            && o.output == (if i < 2 { Yaml } else { Json }) && o.filter == b"."
                            && o.file == args.last().map(KBytes::as_slice),
                        Case::Operands => match i {
                            0 => o.input == Json && o.output == Json && o.flags.raw && o.flags.compact && o.indent == 4,
                            1 => o.input == Json && o.output == Json && o.indent == 32,
                            2 => o.xml_attribute_prefix.is_empty() && o.xml_content_name.is_empty()
                                && o.csv_delimiter == Some(b"") && o.flags.null_input,
                            3..=7 => o.filter == b".n" && o.file == Some(b"-") && o.read_stdin == (i <= 4),
                            8 => o.filter == b".n" && o.file == Some(b"f") && !o.read_stdin,
                            12 => o.flags.null_input && !o.read_stdin && o.filter == b"123",
                            13 => o.indent == 0 && o.output == Json && o.read_stdin,
                            _ => false,
                        },
                        Case::Labels => o.output == Json && o.flags.compact && match i {
                            0..=2 => o.input == Csv && o.csv_header == (i == 1),
                            3 => o.input == Xml && o.xml_attribute_prefix.is_empty() && o.xml_content_name.is_empty(),
                            4 => o.input == Xml && o.xml_attribute_prefix == b"@=Z" && o.xml_content_name == b"a=b",
                            _ => false,
                        },
                    };
                    if !valid { return Err("unexpected options"); }
                }
                _ => return Err("unexpected scan outcome"),
            }
        }
        Ok(())
    }

    #[test]
    fn recorded_options_and_formats() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b1-s1/01-formats.case.json"),
            include_bytes!("../../../../test/cases/l15b1-s1/01-formats.snap.json"), Case::Formats)?;
        replay(include_bytes!("../../../../test/cases/l15b1-s1/02-auto.case.json"),
            include_bytes!("../../../../test/cases/l15b1-s1/02-auto.snap.json"),
            Case::Auto)
    }

    #[test]
    fn recorded_usage_errors() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b1-s1/03-options.case.json"),
            include_bytes!("../../../../test/cases/l15b1-s1/03-options.snap.json"), Case::Errors)
    }

    #[test]
    fn recorded_operands_and_labels() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b1-s1/04-operands.case.json"),
            include_bytes!("../../../../test/cases/l15b1-s1/04-operands.snap.json"), Case::Operands)?;
        replay(include_bytes!("../../../../test/cases/l15b1-s1/05-labels.case.json"),
            include_bytes!("../../../../test/cases/l15b1-s1/05-labels.snap.json"), Case::Labels)
    }

    #[test]
    fn switches_labels_and_positionals() -> Test {
        let b = budget()?;
        let mut m = meter(&b);
        for switches in [
            &[b"-ircensjfP".as_slice()][..],
            &[b"--inplace".as_slice(), b"--raw-output", b"--compact", b"--exit-status", b"--null-input",
              b"--slurp", b"--join-output", b"--front-matter", b"--prettyPrint"][..],
        ] {
            let mut words = switches.to_vec();
            words.extend_from_slice(&[b"--input-format=json", b"--output-format=toml", b"--indent=0",
                b"--xml-attribute-prefix=@", b"--xml-content-name=text", b"--csv-delimiter=|",
                b"--csv-header", b".x", b"a.csv", b"ignored.xml"]);
            let args = argv(&words, &b)?;
            let Scan::Ready(o) = scan(&args, &mut m)? else { return Err("valid switches") };
            let f = o.flags;
            if !(f.inplace && f.raw && f.compact && f.exit_status && f.null_input && f.slurp && f.join
                && f.front_matter && f.pretty) { return Err("switch missing"); }
            if o.input != Format::Json || o.output != Format::Toml || o.indent != 0
                || o.xml_attribute_prefix != b"@" || o.xml_content_name != b"text"
                || o.csv_delimiter != Some(b"|") || !o.csv_header || o.filter != b".x"
                || o.file != Some(b"a.csv") { return Err("explicit overrides"); }
        }
        for (words, status) in [
            (&[b"-i".as_slice()][..], 1), (&[b"--csv-header=false".as_slice()][..], 1),
            (&[b"-I".as_slice(), b"33"][..], 2), (&[b"--indent=-1".as_slice()][..], 2),
            (&[b"-o".as_slice()][..], 1), (&[b"-\xff".as_slice()][..], 1),
        ] {
            if !matches!(scan(&argv(words, &b)?, &mut m)?, Scan::Error(n, _) if n == status) {
                return Err("usage status");
            }
        }
        let dash = argv(&[b".", b"-"], &b)?;
        if !matches!(scan(&dash, &mut m)?, Scan::Ready(o) if o.file == Some(b"-") && o.input == Format::Yaml) {
            return Err("stdin");
        }
        if !matches!(scan(&argv(&[b"-p", b"-o", b"--help"], &b)?, &mut m)?, Scan::Help) {
            return Err("help precedence");
        }
        Ok(())
    }

    #[test]
    fn bounded_scan_and_typed_limits() -> Test {
        let b = budget()?;
        let mut cluster = vec![b'-'];
        cluster.extend(vec![b'r'; BYTE_CHUNK * 3]);
        cluster.push(b'j');
        let mut digits = vec![b'0'; BYTE_CHUNK * 2];
        digits.extend_from_slice(b"32");
        let args = argv(&[&cluster, b"-I", &digits], &b)?;
        let mut limits = Resolved::of_profile(0);
        // One help check, four switch chunks, standalone -I and three indent chunks.
        limits.set("maxWorkUnits", 9);
        let mut m = Meter::new(Caps::of_limits(&limits), &b);
        let mut scanner = Scanner::default();
        if !matches!(scanner.poll(&args, &mut m, || true), Ok(Scan::Yield)) { return Err("zero fuel"); }
        let Scan::Ready(o) = scan(&args, &mut m)? else { return Err("resume") };
        if o.indent != 32 || !o.flags.join || !o.flags.raw || o.filter != b"." { return Err("lost state"); }
        if !matches!(scanner.poll(&args, &mut m, || false),
            Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxWorkUnits", .. }))) { return Err("work cap"); }
        limits.set("maxCsvRows", 1);
        limits.set("maxCsvCells", 3);
        let mut csv = Csv::new(&limits);
        let mut values = Values::new_in(&b);
        let mut doc = Doc { options: &o, values: &mut values, meter: &mut m, csv: &mut csv };
        doc.csv_row().map_err(|_| "row at cap")?;
        doc.csv_cells(3).map_err(|_| "cells at cap")?;
        if !matches!(doc.csv_row(), Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxCsvRows", .. })))
            || !matches!(doc.csv_cells(1), Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxCsvCells", .. }))) {
            return Err("CSV limits");
        }
        if !matches!(doc.unsupported(), QueryFail::Fail(Fail::CmdLimit { limit: "maxWorkUnits", .. })) {
            return Err("terminal failure");
        }
        *doc.meter = meter(&b);
        if !matches!(doc.unsupported(), QueryFail::Parse(s) if s.as_slice() == b"unsupported format") {
            return Err("unprefixed parse detail");
        }
        Ok(())
    }
}
