//! Resumable rg option scan. Values refer to the original argv until the caller drops Options.

use crate::cmd::{support, CmdCtx, CmdPoll};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::limits::I_ARRAY_ELEMENTS;
use crate::mem::{KBytes, KVec};

// L16d 01 and 02. The listing itself is the only source of file type definitions.
pub const HELP: &str = "rg - recursively search for a pattern

Usage: rg [OPTIONS] PATTERN [PATH ...]

Description:
  rg (ripgrep) recursively searches directories for a regex pattern.
  Unlike grep, rg is recursive by default and respects .gitignore files.

  EXAMPLES:
    rg foo                    Search for 'foo' in current directory
    rg foo src/               Search in src/ directory
    rg -i foo                 Case-insensitive search
    rg -w foo                 Match whole words only
    rg -t js foo              Search only JavaScript files
    rg -g '*.ts' foo          Search files matching glob
    rg --hidden foo           Include hidden files
    rg -l foo                 List files with matches only

Options:
  -e, --regexp PATTERN    search for PATTERN (can be used multiple times)
  -f, --file FILE         read patterns from FILE, one per line
  -i, --ignore-case       case-insensitive search
  -s, --case-sensitive    case-sensitive search (overrides smart-case)
  -S, --smart-case        smart case (default: case-insensitive unless pattern has uppercase)
  -F, --fixed-strings     treat pattern as literal string
  -w, --word-regexp       match whole words only
  -x, --line-regexp       match whole lines only
  -v, --invert-match      select non-matching lines
  -r, --replace TEXT      replace matches with TEXT
  -c, --count             print count of matching lines per file
      --count-matches     print count of individual matches per file
  -l, --files-with-matches print only file names with matches
      --files-without-match print file names without matches
      --files             list files that would be searched
  -o, --only-matching     print only matching parts
  -m, --max-count NUM     stop after NUM matches per file
  -q, --quiet             suppress output, exit 0 on match
      --stats             print search statistics
  -n, --line-number       print line numbers (default: on)
  -N, --no-line-number    do not print line numbers
  -I, --no-filename       suppress the prefixing of file names
  -0, --null              use NUL as filename separator
  -b, --byte-offset       show byte offset of each match
      --column            show column number of first match
      --vimgrep           show results in vimgrep format
      --json              show results in JSON Lines format
  -A NUM                  print NUM lines after each match
  -B NUM                  print NUM lines before each match
  -C NUM                  print NUM lines before and after each match
      --context-separator SEP  separator for context groups (default: --)
  -U, --multiline         match patterns across lines
  -z, --search-zip        search in compressed files (gzip only)
  -g, --glob GLOB         include files matching GLOB
  -t, --type TYPE         only search files of TYPE (e.g., js, py, ts)
  -T, --type-not TYPE     exclude files of TYPE
  -L, --follow            follow symbolic links
  -u, --unrestricted      reduce filtering (-u: no ignore, -uu: +hidden, -uuu: +binary)
  -a, --text              search binary files as text
      --hidden            search hidden files and directories
      --no-ignore         don't respect .gitignore/.ignore files
  -d, --max-depth NUM     maximum search depth
      --sort TYPE         sort files (path, none)
      --heading           show file path above matches
      --passthru          print all lines (non-matches use - separator)
      --include-zero      include files with 0 matches in count output
      --type-list         list all available file types
      --help              display this help and exit
";
pub const TYPE_LIST: &str = "bat: *.bat, *.cmd
c: *.c, *.h
clojure: *.clj, *.cljc, *.cljs, *.edn
cpp: *.cpp, *.cc, *.cxx, *.hpp, *.hh, *.hxx, *.h
css: *.css, *.scss, *.sass, *.less
csv: *.csv, *.tsv
docker: Dockerfile, Dockerfile.*, *.dockerfile
go: *.go
graphql: *.graphql, *.gql
html: *.html, *.htm, *.xhtml
ini: *.ini, *.cfg, *.conf
java: *.java
js: *.js, *.mjs, *.cjs, *.jsx
json: *.json, *.jsonc, *.json5
kotlin: *.kt, *.kts
lua: *.lua
make: *.mk, *.mak, Makefile, GNUmakefile, makefile
markdown: *.md, *.mdx, *.markdown, *.mdown, *.mkd
md: *.md, *.mdx, *.markdown, *.mdown, *.mkd
perl: *.pl, *.pm, *.pod, *.t
php: *.php, *.phtml, *.php3, *.php4, *.php5
proto: *.proto
ps: *.ps1, *.psm1, *.psd1
py: *.py, *.pyi, *.pyw
rb: *.rb, *.rake, *.gemspec, Rakefile, Gemfile
rst: *.rst
rust: *.rs
scala: *.scala, *.sc
sh: *.sh, *.bash, *.zsh, *.fish, .bashrc, .zshrc, .profile
sql: *.sql
tex: *.tex, *.ltx, *.sty, *.cls
tf: *.tf, *.tfvars
toml: *.toml, Cargo.toml, pyproject.toml
ts: *.ts, *.tsx, *.mts, *.cts
txt: *.txt, *.text
xml: *.xml, *.xsl, *.xslt
yaml: *.yaml, *.yml
zig: *.zig
";

/// Each bit refers to a row of TYPE_LIST. Unknown positive types still restrict the search.
#[derive(Default)]
pub struct Types {
    include: u64,
    exclude: u64,
    restricted: bool,
}

impl Types {
    fn add(&mut self, name: &[u8], exclude: bool) {
        self.restricted |= !exclude;
        for (i, row) in TYPE_LIST.lines().enumerate() {
            if row.split_once(':').is_some_and(|(key, _)| key.as_bytes() == name) {
                let mask = if exclude { &mut self.exclude } else { &mut self.include };
                *mask |= 1 << i;
                break;
            }
        }
    }

    /// R3 passes a basename. All built-in patterns are exact, prefix or suffix tests.
    pub fn accepts(&self, basename: &[u8]) -> bool {
        if !self.restricted && self.exclude == 0 { return true; }
        let mut accepted = !self.restricted;
        for (i, row) in TYPE_LIST.lines().enumerate() {
            let bit = 1u64 << i;
            if (self.include | self.exclude) & bit == 0 { continue; }
            let Some((_, patterns)) = row.split_once(": ") else { continue };
            if patterns.split(", ").any(|p| match p.as_bytes() {
                [b'*', suffix @ ..] => basename.ends_with(suffix),
                [prefix @ .., b'*'] => basename.starts_with(prefix),
                literal => basename == literal,
            }) {
                if self.exclude & bit != 0 { return false; }
                accepted = true;
            }
        }
        accepted
    }
}

/// (word index, value offset), including attached short and long values.
pub type Value = (usize, usize);

#[derive(Clone, Copy)]
pub enum Pattern {
    Text(Value),
    File(Value),
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Case {
    #[default]
    Smart,
    Ignore,
    Sensitive,
}

#[derive(Default)]
pub struct Flags {
    pub case: Case,
    pub fixed: bool,
    pub word: bool,
    pub line: bool,
    pub invert: bool,
    pub replace: Option<Value>,
    pub multiline: bool,
    pub count: bool,
    pub count_matches: bool,
    pub files_with_matches: bool,
    pub files_without_match: bool,
    pub files: bool,
    pub only_matching: bool,
    pub max_count: Option<u64>,
    pub quiet: bool,
    pub stats: bool,
    pub line_number: Option<bool>,
    pub no_filename: bool,
    pub with_filename: bool,
    pub null: bool,
    pub byte_offset: bool,
    pub column: bool,
    pub vimgrep: bool,
    pub json: bool,
    pub after: u64,
    pub before: u64,
    pub separator: Option<Value>,
    pub zip: bool,
    pub follow: bool,
    pub text: bool,
    pub hidden: bool,
    pub no_ignore: bool,
    pub max_depth: Option<u64>,
    pub sort: Option<Value>,
    pub heading: bool,
    pub passthru: bool,
    pub include_zero: bool,
}

pub struct Options {
    args: KVec<KBytes>,
    pub flags: Flags,
    pub patterns: KVec<Pattern>,
    pub globs: KVec<Value>,
    pub types: Types,
    operands: KVec<Value>,
    first_root: usize,
}

impl Options {
    pub fn new(args: KVec<KBytes>) -> Self {
        let b = args.budget();
        Self {
            flags: Flags::default(), types: Types::default(), first_root: 0,
            patterns: KVec::new_in(b), globs: KVec::new_in(b), operands: KVec::new_in(b), args,
        }
    }

    pub fn value(&self, loc: Value) -> &[u8] {
        support::slice_loc(&self.args, Some(loc))
    }

    pub fn roots(&self) -> &[Value] {
        self.operands.get(self.first_root..).unwrap_or_default()
    }

    pub fn separator(&self) -> &[u8] {
        self.flags.separator.map_or(b"--", |loc| self.value(loc))
    }
}

/// Depth and attached context require complete digit strings. For prefix parses, only
/// the first 20 significant digits can affect saturation, even after many leading zeros.
#[derive(Default)]
struct Number {
    key: u8,
    loc: Value,
    pos: usize,
    started: bool,
    n: Option<u64>,
}

impl Number {
    fn step(&mut self, opts: &mut Options) -> Result<bool, Step> {
        let strict = self.key == b'd' || (self.key != b'm' && self.loc.1 != 0);
        let value = opts.value(self.loc);
        let end = (self.pos + BYTE_CHUNK).min(value.len());
        while let Some(&byte) = value.get(self.pos) {
            if self.pos == end { return Ok(false); }
            self.pos += 1;
            if !strict && !self.started {
                if byte.is_ascii_whitespace() || byte == 11 { continue; }
                self.started = true;
                if byte == b'+' { continue; }
            }
            if !byte.is_ascii_digit() {
                if !strict { break; }
                if self.key == b'd' { return Err(Step::Depth(self.loc)); }
                return Err(Step::Invalid((self.loc.0, self.loc.1 - 1)));
            }
            if self.n.unwrap_or(0) == 0 {
                if byte == b'0' { self.n = Some(0); continue; }
                let tail = value.get(self.pos - 1..).unwrap_or_default();
                self.n = support::parse_js_int(tail.get(..20).unwrap_or(tail)).map(|n| n as u64);
                if !strict { break; }
            }
        }
        let n = self.n;
        let f = &mut opts.flags;
        match self.key {
            b'm' => f.max_count = n,
            b'd' if n.is_none_or(|d| d > crate::num::MAX_SAFE_INT) => return Err(Step::Depth(self.loc)),
            b'd' => f.max_depth = n,
            key => {
                if key != b'A' { f.before = n.unwrap_or(0); }
                if key != b'B' { f.after = n.unwrap_or(0); }
            }
        }
        Ok(true)
    }
}

#[derive(Default)]
pub struct Scanner {
    preview: usize,
    type_list: bool,
    word: usize,
    consumed: usize,
    offset: usize,
    number: Option<Number>,
    diagnostic: Option<(Value, &'static [u8])>,
}

enum Step {
    More,
    Ready,
    List(&'static str),
    Missing,
    Invalid(Value),
    Depth(Value),
}

// Internal keys for the two value options without a short spelling.
const SEPARATOR: u8 = 0;
const SORT: u8 = 1;

// Switches with a short spelling share one dispatch. Keep long names sorted.
const SWITCHES: &[(&[u8], u8)] = &[
    (b"--byte-offset", b'b'),
    (b"--case-sensitive", b's'),
    (b"--count", b'c'),
    (b"--files-with-matches", b'l'),
    (b"--fixed-strings", b'F'),
    (b"--follow", b'L'),
    (b"--ignore-case", b'i'),
    (b"--invert-match", b'v'),
    (b"--line-number", b'n'),
    (b"--line-regexp", b'x'),
    (b"--multiline", b'U'),
    (b"--no-filename", b'I'),
    (b"--no-line-number", b'N'),
    (b"--null", b'0'),
    (b"--only-matching", b'o'),
    (b"--quiet", b'q'),
    (b"--search-zip", b'z'),
    (b"--smart-case", b'S'),
    (b"--text", b'a'),
    (b"--unrestricted", b'u'),
    (b"--with-filename", b'H'),
    (b"--word-regexp", b'w'),
];

impl Scanner {
    fn argument(&mut self, opts: &mut Options, key: u8, loc: Value, cap: u64) -> Result<(), Fail> {
        let f = &mut opts.flags;
        match key {
            b'e' | b'f' => {
                if opts.patterns.len() as u64 >= cap { return Err(Fail::Elements); }
                opts.patterns.try_push(if key == b'e' { Pattern::Text(loc) } else { Pattern::File(loc) })?;
            }
            b'r' => f.replace = Some(loc),
            b'g' => {
                if opts.globs.len() as u64 >= cap { return Err(Fail::Elements); }
                opts.globs.try_push(loc)?;
            }
            b't' | b'T' => opts.types.add(support::slice_loc(&opts.args, Some(loc)), key == b'T'),
            SEPARATOR => f.separator = Some(loc),
            SORT => f.sort = Some(loc),
            _ => self.number = Some(Number { key, loc, ..Number::default() }),
        }
        Ok(())
    }

    #[inline(never)]
    fn step(&mut self, opts: &mut Options, cap: u64) -> Result<Step, Fail> {
        // Exact listing words override even earlier errors and would-be option values.
        if let Some(arg) = opts.args.get(self.preview) {
            self.preview += 1;
            if arg.as_slice() == b"--help" { return Ok(Step::List(HELP)); }
            self.type_list |= arg.as_slice() == b"--type-list";
            return Ok(Step::More);
        }
        if self.type_list { return Ok(Step::List(TYPE_LIST)); }
        if let Some(number) = &mut self.number {
            match number.step(opts) {
                Ok(true) => self.number = None,
                Ok(false) => (),
                Err(error) => return Ok(error),
            }
            return Ok(Step::More);
        }
        let i = self.word;
        let Some(arg) = opts.args.get(i).map(KBytes::as_slice) else {
            // Delay the implicit pattern until all -e/-f requests and --files are known.
            if opts.patterns.is_empty() && !opts.flags.files {
                let Some(&loc) = opts.operands.first() else { return Ok(Step::Missing) };
                self.argument(opts, b'e', loc, cap)?;
                opts.first_root = 1;
            }
            return Ok(Step::Ready);
        };
        if !arg.starts_with(b"-") || arg == b"-" {
            if opts.operands.len() as u64 >= cap { return Err(Fail::Elements); }
            opts.operands.try_push((i, 0))?;
            self.word += 1;
            return Ok(Step::More);
        }

        let (long, len) = (arg.starts_with(b"--"), arg.len());
        let offset = if long { 0 } else { self.offset.max(1) };
        let end = if long { len } else { offset + 1 };
        let opt = arg.get(offset..end).ok_or(Fail::Arguments)?;
        let opt = if long {
            SWITCHES.binary_search_by(|(name, _)| name.cmp(&opt)).ok()
                .and_then(|i| SWITCHES.get(i))
                .map_or(opt, |(_, key)| core::slice::from_ref(key))
        } else { opt };
        let f = &mut opts.flags;
        match opt {
            b"i" => f.case = Case::Ignore,
            b"s" => f.case = Case::Sensitive,
            b"S" => f.case = Case::Smart,
            b"F" => f.fixed = true,
            b"w" => f.word = true,
            b"x" => f.line = true,
            b"v" => f.invert = true,
            b"c" => f.count = true,
            b"--count-matches" => f.count_matches = true,
            b"l" => f.files_with_matches = true,
            b"--files-without-match" => f.files_without_match = true,
            b"--files" => f.files = true,
            b"o" => f.only_matching = true,
            b"q" => f.quiet = true,
            b"--stats" => f.stats = true,
            b"n" => f.line_number = Some(true),
            b"N" => f.line_number = Some(false),
            b"I" => f.no_filename = true,
            b"H" => f.with_filename = true,
            b"0" => f.null = true,
            b"b" => f.byte_offset = true,
            b"--column" => f.column = true,
            b"--vimgrep" => f.vimgrep = true,
            b"--json" => f.json = true,
            b"U" => f.multiline = true,
            b"z" => f.zip = true,
            b"L" => f.follow = true,
            // Each -u advances from the flags already set, including long options.
            b"u" if f.hidden => f.text = true,
            b"u" if f.no_ignore => f.hidden = true,
            b"u" => f.no_ignore = true,
            b"a" => f.text = true,
            b"--hidden" => f.hidden = true,
            b"--no-ignore" => f.no_ignore = true,
            b"--heading" => f.heading = true,
            b"--passthru" => f.passthru = true,
            b"--include-zero" => f.include_zero = true,
            _ => {
                // Only value options accept '='. Bound the search by the longest such name.
                let end = if long {
                    opt.iter().take(b"--context-separator=".len()).position(|&c| c == b'=').unwrap_or(end)
                } else { end };
                let key = match arg.get(offset..end).ok_or(Fail::Arguments)? {
                    b"e" | b"--regexp" => b'e',
                    b"f" | b"--file" => b'f',
                    b"r" | b"--replace" => b'r',
                    b"m" | b"--max-count" => b'm',
                    b"g" | b"--glob" => b'g',
                    b"t" | b"--type" => b't',
                    b"T" | b"--type-not" => b'T',
                    b"d" | b"--max-depth" => b'd',
                    [k @ (b'A' | b'B' | b'C')] if offset == 1 => *k,
                    b"--context-separator" => SEPARATOR,
                    b"--sort" => SORT,
                    _ => return Ok(Step::Invalid((i, offset))),
                };
                // Inside a bundle, value flags consume later words and scanning continues.
                let next = i + 1 + self.consumed;
                let loc = if offset <= 1 && end < len {
                    (i, end + usize::from(long))
                } else if next < opts.args.len() {
                    (next, 0)
                } else {
                    return Ok(Step::Invalid((i, offset)));
                };
                if key == SORT && !matches!(opts.value(loc), b"path" | b"none") {
                    return Ok(Step::Invalid((i, offset)));
                }
                self.argument(opts, key, loc, cap)?;
                if offset <= 1 {
                    self.word = loc.0 + 1;
                    self.offset = 0;
                    return Ok(Step::More);
                }
                self.consumed += 1;
            }
        }
        if end == len {
            self.word += 1 + self.consumed;
            self.consumed = 0;
            self.offset = 0;
        } else {
            self.offset = end;
        }
        Ok(Step::More)
    }
}

/// R5 keeps the scanner in its frame on Yield. For Listing, flush the static text once
/// through the command output path. Diagnostics have already been emitted on Exit.
pub enum Scan {
    Ready,
    Yield,
    Listing(&'static str),
    Exit(i32),
}

impl Scanner {
    #[inline(never)]
    pub fn poll(&mut self, ctx: &mut CmdCtx<'_>, opts: &mut Options) -> Result<Scan, Fail> {
        let cap = ctx.limits().vals[I_ARRAY_ELEMENTS];
        while !ctx.should_yield() {
            ctx.charge_work(1)?;
            if let Some((loc, suffix)) = self.diagnostic {
                let tail = opts.value(loc);
                let end = (self.offset + BYTE_CHUNK).min(tail.len());
                ctx.stderr(tail.get(self.offset..end).ok_or(Fail::Arguments)?)?;
                self.offset = end;
                if end < tail.len() { continue; }
                ctx.stderr(suffix)?;
                return Ok(Scan::Exit(1));
            }
            let diagnostic = match self.step(opts, cap)? {
                Step::More => continue,
                Step::Ready => return Ok(Scan::Ready),
                Step::List(text) => return Ok(Scan::Listing(text)),
                Step::Missing => support::usage_error(ctx, "rg", b"no pattern given", 2)?,
                Step::Invalid(loc) if loc.1 != 0 => support::invalid_bundle_opt(ctx, "rg", opts.value(loc))?,
                Step::Invalid(loc) if opts.value(loc).len() <= BYTE_CHUNK =>
                    support::unknown_option(ctx, "rg", opts.value(loc))?,
                Step::Invalid(loc) => {
                    ctx.stderr(b"rg: unrecognized option '")?;
                    self.diagnostic = Some((loc, b"'\n"));
                    self.offset = 0;
                    continue;
                }
                Step::Depth(loc) => {
                    ctx.stderr(b"rg: invalid --max-depth value: ")?;
                    self.diagnostic = Some((loc, b"\n"));
                    self.offset = 0;
                    continue;
                }
            };
            if let CmdPoll::Done(code) = diagnostic { return Ok(Scan::Exit(code)); }
            return Ok(Scan::Yield);
        }
        Ok(Scan::Yield)
    }
}

/// One cursor per Text or File request. R5 supplies a stable argv slice or VFS buffer.
#[derive(Default)]
pub struct PatternScan {
    start: usize,
    pos: usize,
    upper: bool,
    count: u64,
}

pub enum Next<'a> {
    Yield,
    End,
    Pattern { bytes: &'a [u8], ignore_case: bool },
}

impl PatternScan {
    pub fn poll<'a>(
        &mut self, ctx: &mut CmdCtx<'_>, data: &'a [u8], file: bool, case: Case,
    ) -> Result<Next<'a>, Fail> {
        while !ctx.should_yield() {
            ctx.charge_work(1)?;
            if self.start > data.len() || (file && self.start == data.len()) {
                return Ok(Next::End);
            }
            let end = (self.pos + BYTE_CHUNK).min(data.len());
            let chunk = data.get(self.pos..end).ok_or(Fail::Arguments)?;
            let lf = file.then(|| chunk.iter().position(|&c| c == b'\n')).flatten();
            let prefix = chunk.get(..lf.unwrap_or(chunk.len())).ok_or(Fail::Arguments)?;
            self.upper |= prefix.iter().any(u8::is_ascii_uppercase);
            self.pos += prefix.len();
            if lf.is_none() && self.pos < data.len() { continue; }
            if self.count >= ctx.limits().vals[I_ARRAY_ELEMENTS] { return Err(Fail::Elements); }
            self.count += 1;
            let bytes = data.get(self.start..self.pos).ok_or(Fail::Arguments)?;
            let ignore_case = case == Case::Ignore || (case == Case::Smart && !self.upper);
            self.upper = false;
            self.pos += 1;
            self.start = self.pos;
            return Ok(Next::Pattern { bytes, ignore_case });
        }
        Ok(Next::Yield)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::{dyn_frame, CmdFrame};
    use crate::fiber::{CancelReason, Fiber, Opts, Outcome, Status, Step as Run};
    use crate::fs::Vfs;
    use crate::mem::{Budget, KBox, KRc, LimitId};
    use crate::shell::{Config, Shell};
    use crate::util::bytes_in;

    type Check = Result<(), &'static str>;

    fn options(b: &Budget, args: &[&str]) -> Result<Options, &'static str> {
        let mut v = KVec::new_in(b);
        for word in args {
            v.try_push(bytes_in(word.as_bytes(), b).map_err(|_| "arg")?).map_err(|_| "args")?;
        }
        Ok(Options::new(v))
    }

    struct Probe {
        opts: Options,
        scanner: Scanner,
        lines: PatternScan,
        data: Option<KBytes>,
    }

    impl CmdFrame for Probe {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            if let Some(data) = &self.data {
                loop {
                    match self.lines.poll(ctx, data, true, Case::Smart)? {
                        Next::Yield => return Ok(CmdPoll::Yield),
                        Next::End => return Ok(CmdPoll::Done(0)),
                        Next::Pattern { bytes, ignore_case } => {
                            ctx.stdout(if ignore_case { b"i:" } else { b"s:" })?;
                            ctx.stdout(bytes)?;
                            ctx.stdout(b"\n")?;
                        }
                    }
                }
            }
            match self.scanner.poll(ctx, &mut self.opts)? {
                Scan::Ready => Ok(CmdPoll::Done(0)),
                Scan::Exit(code) => Ok(CmdPoll::Done(code)),
                Scan::Listing(text) => { ctx.stdout(text.as_bytes())?; Ok(CmdPoll::Done(0)) }
                Scan::Yield => Ok(CmdPoll::Yield),
            }
        }
    }

    fn probe(args: &[&str], data: Option<&[u8]>, overrides: &[(&str, u64)]) -> Result<Fiber, &'static str> {
        let ceiling = 1 << 30;
        crate::mem::testing::reset(ceiling);
        let b = Budget::root(LimitId::HEADROOM, ceiling).map_err(|_| "budget")?;
        let root = Vfs::create(1 << 20, LimitId(30)).map_err(|_| "fs")?;
        let cfg = Config { profile: 1, overrides, ..Config::default() };
        let sh = Shell::create(KRc::try_new_in(root, &b).map_err(|_| "vfs")?, &cfg, ceiling)
            .map_err(|_| "shell")?;
        let mut f = Fiber::spawn(KRc::try_new_in(sh, &b).map_err(|_| "rc")?, None,
            &Opts { script: b"exit $?", ..Opts::default() }).map_err(|_| "spawn")?;
        let frame = Probe {
            opts: options(f.live_budget(), args)?,
            scanner: Scanner::default(), lines: PatternScan::default(),
            data: data.map(|s| bytes_in(s, f.live_budget())).transpose().map_err(|_| "data")?,
        };
        f.active = Some(dyn_frame(KBox::try_new_in(frame, f.live_budget()).map_err(|_| "box")?));
        Ok(f)
    }

    fn verify(mut f: Fiber, code: i32, stdout: &[u8], stderr: &[u8]) -> Check {
        for _ in 0..1000 {
            match f.run(1) {
                Run::OutOfFuel => continue,
                Run::Host { .. } => return Err("unexpected host"),
                Run::Done(result) => {
                    let mut buf = Vec::new();
                    for (err, expected) in [(false, stdout), (true, stderr)] {
                        f.drain_output(err, 1 << 20, |chunk| buf.extend_from_slice(chunk));
                        if buf != expected { return Err("unexpected output"); }
                        buf.clear();
                    }
                    return (result.exit == code).then_some(()).ok_or("unexpected status");
                }
            }
        }
        Err("did not make progress")
    }

    #[test]
    fn recorded_diagnostics_and_listings() -> Check {
        for (args, code, err) in [
            (&[][..], 2, "rg: no pattern given\n"),
            (&["--ignore-case=true"][..], 1, "rg: unrecognized option '--ignore-case=true'\n"),
            (&["--help=foo"][..], 1, "rg: unrecognized option '--help=foo'\n"),
            (&["--sort", "bad"][..], 1, "rg: unrecognized option '--sort'\n"),
            (&["--sort="][..], 1, "rg: unrecognized option '--sort='\n"),
            (&["--sort=bad"][..], 1, "rg: unrecognized option '--sort=bad'\n"),
            (&["--bad"][..], 1, "rg: unrecognized option '--bad'\n"),
            (&["-id2", "1"][..], 1, "rg: invalid option -- '2'\n"),
            (&["-id2", "--files"][..], 1, "rg: invalid --max-depth value: --files\n"),
            (&["-e"][..], 1, "rg: invalid option -- 'e'\n"),
            (&["-g"][..], 1, "rg: invalid option -- 'g'\n"),
            (&["--", "-foo", "a.js"][..], 1, "rg: unrecognized option '--'\n"),
        ] {
            verify(probe(args, None, &[])?, code, b"", err.as_bytes())?;
        }
        for (args, text) in [
            (&["--help"][..], HELP), (&["--type-list"][..], TYPE_LIST),
            (&["--bad", "--help"][..], HELP), (&["--", "--help"][..], HELP),
            (&["-e", "--help"][..], HELP), (&["-d", "x", "--type-list"][..], TYPE_LIST),
            (&["--type-list", "--help"][..], HELP), (&["--help", "--type-list"][..], HELP),
            (&["--sort", "--type-list"][..], TYPE_LIST),
        ] {
            verify(probe(args, None, &[])?, 0, text.as_bytes(), b"")?;
        }
        parse(&["-e--help", "--regexp=--help", "-e--type-list"])?;
        Ok(())
    }

    #[test]
    fn tiny_fuel_resume_cancel_and_limits() -> Check {
        let bundle = String::from("-") + &"u".repeat(10000);
        let mut f = probe(&[&bundle, "foo"], None, &[])?;
        if !matches!(f.run(1), Run::OutOfFuel) || f.cancel(CancelReason::Aborted).status != Status::Aborted {
            return Err("cancel");
        }
        drop(f);
        verify(probe(&[&bundle, "foo"], None, &[])?, 0, b"", b"")?;
        let limits = [("maxArrayElements", 2)];
        verify(probe(&[], Some(b"foo\nnone\n"), &limits)?, 0, b"i:foo\ni:none\n", b"")?;
        let mut f = probe(&[], Some(b"a\nb\nc"), &limits)?;
        if !matches!(f.run(100), Run::Done(r) if r.exit == 126 && r.status == Status::LimitExceeded) {
            return Err("file pattern cap");
        }
        drop(f);
        let mut f = probe(&[&bundle, "foo"], None, &[("maxWorkUnits", 100)])?;
        if !matches!(f.run(100), Run::Done(r) if r.exit == 126 && r.status == Status::LimitExceeded) {
            return Err("work limit");
        }
        drop(f);
        verify(probe(&[], Some(b"FOO\n\0foo\nbar"), &[])?, 0, b"s:FOO\ni:\0foo\ni:bar\n", b"")?;
        let bad = String::from("--") + &"x".repeat(8192);
        let err = String::from("rg: unrecognized option '") + &bad + "'\n";
        verify(probe(&[&bad], None, &[])?, 1, b"", err.as_bytes())
    }

    #[test]
    fn switch_names_are_strictly_sorted() -> Check {
        if SWITCHES.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
            return Err("long switch lookup requires sorted, unique names");
        }
        Ok(())
    }

    fn parse(args: &[&str]) -> Result<Options, &'static str> {
        let b = Budget::root(LimitId(44), 1 << 20).map_err(|_| "budget")?;
        let mut opts = options(&b, args)?;
        let mut scanner = Scanner::default();
        for _ in 0..1000 {
            match scanner.step(&mut opts, 100).map_err(|_| "scan limit")? {
                Step::More => continue,
                Step::Ready => return Ok(opts),
                _ => return Err("unexpected terminal option"),
            }
        }
        Err("scan stalled")
    }

    #[test]
    fn attached_long_values() -> Check {
        let opts = parse(&["--regexp=", "--file=words", "--replace=a=b", "--max-count=1",
            "--glob=*.js", "--type=js", "--type-not=ts", "--max-depth=01",
            "--context-separator=SEP", "--sort=path", "a.js"])?;
        let f = &opts.flags;
        if !matches!(&*opts.patterns, [Pattern::Text(p), Pattern::File(q)]
            if opts.value(*p).is_empty() && opts.value(*q) == b"words")
            || !matches!(opts.roots(), [r] if opts.value(*r) == b"a.js")
            || !matches!(&*opts.globs, [g] if opts.value(*g) == b"*.js")
            || !opts.types.accepts(b"a.js") || opts.types.accepts(b"a.ts")
            || f.max_count != Some(1) || f.max_depth != Some(1) || opts.separator() != b"SEP"
            || !f.replace.is_some_and(|p| opts.value(p) == b"a=b")
            || !f.sort.is_some_and(|p| opts.value(p) == b"path") {
            return Err("attached values");
        }
        let empty = parse(&["--max-count=", "--type=", "--sort=none", "--files"])?;
        if empty.flags.max_count.is_some() || empty.types.accepts(b"a.js") { return Err("empty value"); }
        Ok(())
    }

    #[test]
    fn ordered_requests_and_roots() -> Check {
        let opts = parse(&["-m", "x", "foo"])?;
        if opts.flags.max_count.is_some() || opts.flags.case != Case::Smart || !opts.roots().is_empty()
            || !matches!(&*opts.patterns, [Pattern::Text(p)] if opts.value(*p) == b"foo") {
            return Err("implicit pattern");
        }
        for args in [
            &["-e", "foo", "-e", "nil", "a.js"][..],
            &["a.js", "--regexp", "foo", "-enil"][..],
            &["-iee", "foo", "nil", "a.js"][..],
        ] {
            let opts = parse(args)?;
            if !matches!(&*opts.patterns, [Pattern::Text(a), Pattern::Text(b)]
                if opts.value(*a) == b"foo" && opts.value(*b) == b"nil")
                || !matches!(opts.roots(), [a] if opts.value(*a) == b"a.js") {
                return Err("repeated -e");
            }
        }
        let opts = parse(&["-f", "words", "a.js"])?;
        if !matches!(&*opts.patterns, [Pattern::File(p)] if opts.value(*p) == b"words")
            || !matches!(opts.roots(), [a] if opts.value(*a) == b"a.js") {
            return Err("file request");
        }
        let opts = parse(&["-efoo", "--file", "words", "-e", "nil", "sub", "-"])?;
        if !matches!(&*opts.patterns, [Pattern::Text(_), Pattern::File(_), Pattern::Text(_)])
            || !matches!(opts.roots(), [a,b] if opts.value(*a) == b"sub" && opts.value(*b) == b"-") {
            return Err("request order");
        }
        Ok(())
    }

    #[test]
    fn file_types_and_ordered_globs() -> Check {
        let unknown = parse(&["-t", "unknown", "foo"])?;
        let js = parse(&["--files", "-t", "js"])?;
        if unknown.types.accepts(b"a.js") || !js.patterns.is_empty() || !js.flags.files
            || !js.types.accepts(b"a.js") || !js.types.accepts(b"t.js") || js.types.accepts(b"z.ts") {
            return Err("positive type");
        }
        let ts = parse(&["--files", "-T", "js", "-g", "*.ts"])?;
        let neg = parse(&["--files", "-g", "!*.js"])?;
        if ts.types.accepts(b"a.js") || !ts.types.accepts(b"z.ts")
            || !matches!(&*ts.globs, [g] if ts.value(*g) == b"*.ts")
            || !matches!(&*neg.globs, [g] if neg.value(*g) == b"!*.js") {
            return Err("exclusion or glob");
        }
        let opts = parse(&["--files", "-tdocker", "-tmake", "-tcpp", "-Tc", "-g*", "-g!sub/*", "sub"])?;
        if ![b"Dockerfile".as_slice(), b"Dockerfile.dev", b"GNUmakefile", b"x.cc"]
            .iter().all(|n| opts.types.accepts(n)) || opts.types.accepts(b"x.h")
            || !matches!(&*opts.globs, [a,b] if opts.value(*a) == b"*" && opts.value(*b) == b"!sub/*")
            || !matches!(opts.roots(), [a] if opts.value(*a) == b"sub") {
            return Err("mixed filters");
        }
        Ok(())
    }

    #[test]
    fn numeric_forms() -> Check {
        let bad = "0".repeat(4096) + "1x";
        for value in ["", "x", "-1", "2.5", "1e2", "+1", " 1", "9007199254740992", &bad] {
            let err = String::from("rg: invalid --max-depth value: ") + value + "\n";
            let attached = String::from("--max-depth=") + value;
            verify(probe(&["-d1", "-d", value, "--files"], None, &[])?, 1, b"", err.as_bytes())?;
            verify(probe(&[&attached], None, &[])?, 1, b"", err.as_bytes())?;
        }
        for (arg, key) in [("-A2x", "A"), ("-B+2", "B"), ("-C2.5", "C"), ("-B 2", "B"), ("-iA2", "A")] {
            let err = String::from("rg: invalid option -- '") + key + "'\n";
            verify(probe(&[arg, "foo"], None, &[])?, 1, b"", err.as_bytes())?;
        }
        let big = String::from("-C") + &"9".repeat(4096);
        let a = parse(&["-d9007199254740991", &big, "-m2x", "foo"])?;
        let b = parse(&["-C", "x", "-A", "2.5", "-B", "-1", "--max-count=1e2", "foo"])?;
        if a.flags.max_depth != Some(crate::num::MAX_SAFE_INT) || a.flags.after != i64::MAX as u64
            || a.flags.max_count != Some(2) || b.flags.before != 0 || b.flags.after != 2
            || b.flags.max_count != Some(1) { return Err("numeric forms"); }
        Ok(())
    }

    #[test]
    fn unrestricted_uses_current_filters() -> Check {
        for (args, no_ignore, text) in [
            (&["--files", "--hidden", "-u"][..], false, true),
            (&["--files", "--hidden", "-s", "-uu"], false, true),
            (&["--files", "--hidden", "--unrestricted"], false, true),
            (&["--files", "-u", "--hidden"], true, false),
            (&["--files", "--no-ignore", "-u"], true, false),
            (&["--files", "--hidden", "--no-ignore"], true, false),
        ] {
            let f = parse(args)?.flags;
            if !f.hidden || f.no_ignore != no_ignore || f.text != text {
                return Err("unrestricted flag order");
            }
        }
        Ok(())
    }

    #[test]
    fn bundles_counts_and_controls() -> Check {
        let n = String::from(" +") + &"0".repeat(5000) + "17";
        let opts = parse(&["-isSFwxvcloqnNI0bUzLuuu", "-m", &n, "-d3", "-C2", "-A1", "-B4",
            "--column", "--vimgrep", "--json", "--stats", "--heading", "--include-zero",
            "--passthru", "--count-matches", "--files-without-match", "--sort", "path",
            "--context-separator", "SEP", "-r", "$0", "foo"])?;
        let f = &opts.flags;
        if !(f.case == Case::Smart && f.fixed && f.word && f.line && f.invert && f.count
            && f.files_with_matches && f.only_matching && f.quiet && f.line_number == Some(false)
            && f.no_filename && f.null && f.byte_offset && f.multiline && f.zip && f.follow
            && f.no_ignore && f.hidden && f.text && f.max_count == Some(17) && f.max_depth == Some(3)
            && f.before == 4 && f.after == 1 && f.column && f.vimgrep && f.json && f.stats
            && f.heading && f.include_zero && f.passthru && f.count_matches && f.files_without_match
            && f.sort.is_some_and(|p| opts.value(p) == b"path") && opts.separator() == b"SEP"
            && f.replace.is_some_and(|p| opts.value(p) == b"$0")) {
            return Err("bundles or controls");
        }
        let a = parse(&["--ignore-case", "-u", "-C", "3", "FOO"])?;
        let b = parse(&["--case-sensitive", "-uu", "-m1", "foo"])?;
        if a.flags.case != Case::Ignore || !a.flags.no_ignore || a.flags.hidden || a.flags.text
            || a.flags.before != 3 || a.flags.after != 3 || a.separator() != b"--"
            || b.flags.case != Case::Sensitive || !b.flags.hidden || b.flags.text
            || b.flags.max_count != Some(1) {
            return Err("case, context or unrestricted");
        }
        Ok(())
    }

    #[test]
    fn allocation_limit_is_typed_and_released() -> Check {
        let b = Budget::root(LimitId(44), 4096).map_err(|_| "budget")?;
        let mut opts = options(&b, &["-efoo"])?;
        let held = 4096 - b.used();
        b.charge(held).map_err(|_| "charge")?;
        let mut scanner = Scanner { preview: 1, ..Scanner::default() };
        let result = scanner.step(&mut opts, 1);
        b.release(held);
        drop(opts);
        if !matches!(result, Err(Fail::Mem(_))) || b.used() != 0 {
            return Err("allocation failure or release");
        }
        Ok(())
    }
}
