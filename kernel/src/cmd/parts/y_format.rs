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
        // Same indices as the two CSV rows of limits::LIMITS.
        Self { rows: 0, cells: 0, max_rows: limits.vals[17], max_cells: limits.vals[18] }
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
    positional: bool,
    filter: Option<Loc>,
    file: Option<Loc>,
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
        if self.flags.inplace && file.is_none() {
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
            csv_header: true,
            filter: self.filter.map(at).unwrap_or(b"."),
            file,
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
            b"--csv-header" => return true,
            _ => return false,
        };
        *slot = true;
        true
    }

    fn value<'a>(&mut self, word: &'a [u8], key: &[u8], loc: Loc, args: &'a [KBytes]) -> Option<Scan<'a>> {
        let raw = args.get(loc.0).and_then(|arg| arg.get(loc.1..)).unwrap_or(b"undefined");
        match key {
            b"p" | b"--input-format" => match Format::parse(raw) {
                Some(format) => self.input = Some(format),
                None => return Some(Scan::Error(1, [b"yq: invalid option -- 'p ", raw, b"'\n"])),
            },
            b"o" | b"--output-format" => match Format::parse(raw) {
                Some(format) => self.output = format,
                None => return Some(Scan::Error(1, [b"yq: invalid option -- 'o ", raw, b"'\n"])),
            },
            b"I" | b"--indent" => self.digits = Some((loc, 0)),
            b"--xml-attribute-prefix" => self.prefix = Some(loc),
            b"--xml-content-name" => self.content = Some(loc),
            b"--csv-delimiter" => self.delimiter = Some(loc),
            _ => return Some(Scan::Error(1, [b"yq: unrecognized option '", word, b"'\n"])),
        }
        None
    }

    fn indent_step<'a>(&mut self, args: &'a [KBytes], loc: Loc, pos: usize) -> Option<Scan<'a>> {
        let raw = args.get(loc.0).and_then(|arg| arg.get(loc.1..)).unwrap_or(b"undefined");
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
            if self.positional || word == b"-" || !word.starts_with(b"-") {
                if self.filter.is_none() {
                    self.filter = Some((index, 0));
                } else if self.file.is_none() {
                    self.file = Some((index, 0));
                }
            } else if word == b"--" {
                self.positional = true;
            } else if word.starts_with(b"--") {
                if self.switch(word) { continue; }
                // Bound the search by the longest key, including the two dashes.
                let eq = word.iter().take(b"--xml-attribute-prefix=".len()).position(|&b| b == b'=');
                let key = eq.and_then(|n| word.get(..n)).unwrap_or(word);
                let loc = self.value_loc(index, eq.map(|n| n + 1));
                if let Some(error) = self.value(word, key, loc, args) { return Ok(error); }
            } else if let Some(error) = self.bundle(index, word, args) {
                return Ok(error);
            }
        }
        Ok(self.finish(args))
    }

    fn value_loc(&mut self, index: usize, attached: Option<usize>) -> Loc {
        if let Some(offset) = attached { return (index, offset); }
        let loc = (self.arg, 0);
        self.arg = self.arg.saturating_add(1);
        loc
    }

    fn bundle<'a>(&mut self, index: usize, word: &'a [u8], args: &'a [KBytes]) -> Option<Scan<'a>> {
        let start = self.short.max(1);
        self.short = 0;
        let end = start.saturating_add(BYTE_CHUNK).min(word.len());
        for i in start..end {
            let key = word.get(i..i + 1)?;
            if self.switch(key) { continue; }
            if matches!(key, b"p" | b"o" | b"I") {
                let loc = self.value_loc(index, (i + 1 < word.len()).then_some(i + 1));
                return self.value(word, key, loc, args);
            }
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

    fn replay(case: &[u8], snapshot: &[u8], formats: &[Format]) -> Test {
        let budget = budget()?;
        let mut values = Values::new_in(&budget);
        let mut meter = meter(&budget);
        let inputs = steps(case, &mut values, &mut meter)?;
        let expected = steps(snapshot, &mut values, &mut meter)?;
        if inputs.len() != formats.len() || inputs.len() != expected.len() { return Err("step count"); }
        for (i, ((step, snap), &format)) in inputs.into_iter().zip(expected).zip(formats).enumerate() {
            // The only quoted word in these two cases is '[1,2]'.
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
                Scan::Help if i == 0 && text(&mut values, snap, b"stdout")?.starts_with(b"yq - ") => {}
                Scan::Ready(o) => {
                    if o.input != format || o.indent != 2 || o.xml_attribute_prefix != b"+@"
                        || o.xml_content_name != b"+content" || !o.csv_header || o.csv_delimiter.is_some() {
                        return Err("inference or defaults");
                    }
                    if formats.len() == 7 {
                        let output = if i < 2 { Format::Yaml } else { Format::Json };
                        if o.output != output || o.filter != b"." || o.file != args.last().map(KBytes::as_slice)
                            || status != Value::Num(0.0) { return Err("02-auto"); }
                    } else {
                        match i {
                            6 if o.output == Format::Json && o.file == Some(b"nope") && status == Value::Num(2.0) => {}
                            7 if o.flags.null_input && o.output == Format::Yaml && o.filter == b"." => {}
                            8 if o.flags.null_input && o.output == Format::Json && o.flags.compact
                                && o.filter == b"[1,2]" => {}
                            _ => return Err("01-formats"),
                        }
                    }
                }
                _ => return Err("unexpected scan outcome"),
            }
        }
        Ok(())
    }

    #[test]
    fn recorded_options_and_formats() -> Test {
        use Format::*;
        replay(include_bytes!("../../../../test/cases/l15b1-s1/01-formats.case.json"),
            include_bytes!("../../../../test/cases/l15b1-s1/01-formats.snap.json"), &[Yaml; 9])?;
        replay(include_bytes!("../../../../test/cases/l15b1-s1/02-auto.case.json"),
            include_bytes!("../../../../test/cases/l15b1-s1/02-auto.snap.json"),
            &[Json, Csv, Ini, Toml, Xml, Csv, Yaml])
    }
}
