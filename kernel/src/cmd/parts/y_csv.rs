//! L15b-3 §5.2. CSV and TSV input for yq.
use super::y_format::Doc;
use crate::cmd::jq_core::{ArrayId, Meter, QueryFail, TextId, Value, Values};
use crate::cmd::support::fmt_u64;
use crate::fiber::BYTE_CHUNK;
use crate::mem::{Budget, KBytes, KMap, KVec, MemError};
use crate::num::{next_utf8_recovery, PrintfFloatScan};

#[derive(Default)]
struct Cursor {
    pos: usize,
    field: Field,
    matched: usize,
}

#[derive(Default)]
enum Field {
    #[default]
    Start,
    Plain,
    Seek { at: usize, close: Option<usize> },
    Quoted { end: usize, after: usize },
}

enum Part<'a> {
    Data(&'a [u8], u32),
    Skip,
    Separator,
    End,
}

impl Cursor {
    // Compare one byte per step so even overlapping long delimiters yield.
    fn separator(&mut self, tail: &[u8], delimiter: &[u8]) -> Option<bool> {
        if tail.len() < delimiter.len() || tail.get(self.matched) != delimiter.get(self.matched) {
            self.matched = 0;
            return Some(false);
        }
        self.matched += 1;
        if self.matched < delimiter.len() { return None; }
        self.matched = 0;
        Some(true)
    }

    // The sampler and decoder must agree on which separators are structural.
    fn next<'a>(&mut self, input: &'a [u8], delimiter: &[u8]) -> Part<'a> {
        let tail = input.get(self.pos..).unwrap_or_default();
        let Some(&byte) = tail.first() else { return Part::End };
        match self.field {
            Field::Start if byte == b'"' => {
                self.pos += 1;
                self.field = Field::Seek { at: self.pos, close: None };
                return Part::Skip;
            }
            // Locate a valid closing quote before collapsing any pairs.
            // Without one, the oracle keeps the entire remainder verbatim.
            Field::Seek { at, close } => {
                let rest = input.get(at..).unwrap_or_default();
                if let Some(end) = close {
                    let Some(found) = self.separator(rest, delimiter) else { return Part::Skip };
                    if found || matches!(rest.first(), None | Some(b'\r' | b'\n')) {
                        self.field = Field::Quoted { end, after: at };
                        return Part::Skip;
                    }
                    if rest.first().is_some_and(u8::is_ascii_whitespace) {
                        self.field = Field::Seek { at: at + 1, close };
                        return Part::Skip;
                    }
                }
                self.field = if rest.is_empty() {
                    Field::Quoted { end: at, after: at }
                } else if rest.starts_with(b"\"\"") {
                    Field::Seek { at: at + 2, close: None }
                } else {
                    Field::Seek { at: at + 1, close: rest.starts_with(b"\"").then_some(at) }
                };
                return Part::Skip;
            }
            Field::Quoted { end, after } => {
                if self.pos == end {
                    self.pos = after;
                    self.field = Field::Plain;
                    return Part::Skip;
                }
                if end < input.len() && tail.starts_with(b"\"\"") {
                    self.pos += 2;
                    return Part::Data(b"\"", 1);
                }
            }
            Field::Start | Field::Plain => {
                if matches!(byte, b'\n' | b'\r') {
                    self.pos += 1 + usize::from(tail.starts_with(b"\r\n"));
                    self.field = Field::Start;
                    return Part::End;
                }
                let Some(found) = self.separator(tail, delimiter) else { return Part::Skip };
                if found {
                    self.pos += delimiter.len();
                    self.field = Field::Start;
                    return Part::Separator;
                }
                self.field = Field::Plain;
            }
        }
        let (cp, width) = next_utf8_recovery(tail);
        self.pos += width;
        let bytes = if width == 1 && byte >= 128 { "�".as_bytes() } else { tail.get(..width).unwrap_or_default() };
        Part::Data(bytes, 1 + u32::from(cp > 0xffff))
    }
}

const BOM: &[u8] = b"\xef\xbb\xbf";
const CANDIDATES: [&[u8]; 3] = [b",", b"\t", b";"];

#[derive(Default)]
struct Sample {
    cursor: Cursor,
    separators: usize,
    data: bool,
    rows: usize,
    widths: [usize; 10],
    index: usize,
    best: (usize, usize),
    selected: Option<&'static [u8]>,
}

impl Sample {
    // Rank the modal separator count by frequency, width, then candidate
    // order. Sparse punctuation averaging below one separator per row
    // does not establish a delimiter.
    fn score(&self) -> (usize, usize) {
        let widths = self.widths.get(..self.rows).unwrap_or_default();
        if widths.iter().sum::<usize>() < self.rows { return (0, 0); }
        widths.iter().map(|&n| (widths.iter().filter(|&&w| w == n).count(), n))
            .max().unwrap_or_default()
    }

    fn step(&mut self, input: &[u8], meter: &mut Meter) -> Result<Option<&'static [u8]>, QueryFail> {
        let Some(&delimiter) = CANDIDATES.get(self.index) else { return Ok(self.selected) };
        meter.charge(BYTE_CHUNK as u64)?;
        for _ in 0..BYTE_CHUNK {
            if self.cursor.pos == input.len() || self.rows == self.widths.len() { break; }
            let part = self.cursor.next(input, delimiter);
            if matches!(part, Part::Data(..)) { self.data = true; }
            if matches!(part, Part::Separator) { self.separators += 1; }
            if !matches!(part, Part::End) && self.cursor.pos < input.len() { continue; }
            if !self.data && self.separators == 0 { continue; }
            *self.widths.get_mut(self.rows).ok_or(MemError::Overflow)? = self.separators;
            self.data = false;
            self.separators = 0;
            self.rows += 1;
        }
        if self.cursor.pos < input.len() && self.rows < self.widths.len() { return Ok(None); }
        let score = self.score();
        let (best, selected) = if score > self.best {
            (score, Some(delimiter))
        } else {
            (self.best, self.selected)
        };
        *self = Self { best, selected, index: self.index + 1, ..Self::default() };
        Ok((self.index == CANDIDATES.len()).then_some(selected.unwrap_or(b",")))
    }
}

fn intern(doc: &mut Doc<'_>, bytes: &[u8], units: u64) -> Result<TextId, QueryFail> {
    doc.meter.string(units)?;
    doc.meter.charge((bytes.len() as u64).saturating_mul(3))?;
    Ok(doc.values.try_text(bytes, u32::try_from(units).map_err(|_| MemError::Overflow)?)?)
}

// PrintfFloatScan accepts a prefix. Track the CSV decimal grammar during
// tokenization so trailing data keeps the original cell as text.
#[derive(Default, Clone, Copy)]
enum Decimal {
    #[default]
    Start,
    Sign, Integer, Point, Fraction, Exponent, PowerSign, Power, Trailing, Text,
}

impl Decimal {
    fn feed(&mut self, byte: u8) {
        use Decimal::*;
        *self = match (*self, byte) {
            (Start, b'-') => Sign,
            (Start | Sign | Integer, b'0'..=b'9') => Integer,
            (Start | Sign, b'.') => Point,
            (Integer, b'.') | (Point | Fraction, b'0'..=b'9') => Fraction,
            (Integer | Fraction, b'e' | b'E') => Exponent,
            (Exponent, b'+' | b'-') => PowerSign,
            (Exponent | PowerSign | Power, b'0'..=b'9') => Power,
            (Start, b' ' | b'\t' | b'\r' | b'\n') => Start,
            (Integer | Fraction | Power | Trailing, b' ' | b'\t' | b'\r' | b'\n') => Trailing,
            _ => Text,
        };
    }

    fn complete(self) -> bool {
        matches!(self, Self::Integer | Self::Fraction | Self::Power | Self::Trailing)
    }
}

fn typed(doc: &mut Doc<'_>, bytes: &[u8], units: u64, number: Option<f64>) -> Result<Value, QueryFail> {
    Ok(match bytes {
        b"" => Value::Null,
        b"true" | b"TRUE" => Value::Bool(true),
        b"false" | b"FALSE" => Value::Bool(false),
        _ => match number {
            Some(n) if n.abs() < 9007199254740992.0 => Value::Num(n),
            _ => Value::Text(intern(doc, bytes, units)?),
        },
    })
}

// Reserve every literal name first, so a generated suffix never takes the
// name of a later column. Each retry advances one base's suffix permanently.
struct Headers {
    keys: KVec<TextId>,
    suffix: KMap<TextId, u64>,
    at: usize,
}

impl Headers {
    fn new(budget: &Budget) -> Self {
        Self { keys: KVec::new_in(budget), suffix: KMap::new_in(budget), at: 0 }
    }

    fn add(&mut self, key: TextId) -> Result<(), QueryFail> {
        self.suffix.try_insert(key, 0)?;
        self.keys.try_push(key)?;
        Ok(())
    }

    fn rename(&mut self, doc: &mut Doc<'_>, buf: &mut KBytes) -> Result<(), QueryFail> {
        doc.meter.charge(1)?;
        let key = self.keys.get_mut(self.at).ok_or(MemError::Overflow)?;
        let next = self.suffix.get_mut(key).ok_or(MemError::Overflow)?;
        let n = *next;
        *next = n.checked_add(1).ok_or(MemError::Overflow)?;
        if n != 0 {
            let mut digits = [0; 20];
            let tail = fmt_u64(n, &mut digits);
            let units = doc.values.units(*key) as u64 + 1 + tail.len() as u64;
            doc.meter.string(units)?;
            let base = doc.values.text(*key);
            doc.meter.charge((base.len() + 1 + tail.len()) as u64)?;
            buf.clear();
            buf.try_extend_from_slice(base)?;
            buf.try_push(b'_')?;
            buf.try_extend_from_slice(tail)?;
            let name = intern(doc, buf, units)?;
            buf.clear();
            if self.suffix.contains_key(&name) { return Ok(()); }
            self.suffix.try_insert(name, 1)?;
            *key = name;
        }
        self.at += 1;
        Ok(())
    }
}

fn push(doc: &mut Doc<'_>, id: ArrayId, value: Value) -> Result<(), QueryFail> {
    doc.meter.member(true, doc.values.array(id).len())?;
    Ok(doc.values.try_push(id, value)?)
}

fn set(doc: &mut Doc<'_>, row: Value, key: TextId, value: Value) -> Result<(), QueryFail> {
    let Value::Object(id) = row else { return Err(MemError::Overflow.into()) };
    doc.meter.member(false, doc.values.object_len(id))?;
    Ok(doc.values.try_set(id, key, value)?)
}

#[derive(Default)]
struct Record {
    row: Option<Value>,
    extra: Option<ArrayId>,
    column: usize,
}

impl Record {
    fn append(&mut self, doc: &mut Doc<'_>, headers: &Headers, value: Value) -> Result<(), QueryFail> {
        let row = self.row.ok_or(MemError::Overflow)?;
        if let Value::Array(id) = row {
            push(doc, id, value)?;
        } else if let Some(&key) = headers.keys.get(self.column) {
            set(doc, row, key, value)?;
        } else {
            let id = match self.extra {
                Some(id) => id,
                None => {
                    doc.meter.depth(3)?;
                    let key = intern(doc, b"__parsed_extra", 14)?;
                    let id = doc.values.try_array()?;
                    set(doc, row, key, Value::Array(id))?;
                    self.extra = Some(id);
                    id
                }
            };
            push(doc, id, value)?;
        }
        self.column += 1;
        Ok(())
    }
}

/// Retain this state across command polls. The input and options must stay
/// unchanged until completion. No borrow into either survives a yield.
pub(crate) struct CsvReader {
    left: usize,
    right: usize,
    trimmed: bool,
    sample: Sample,
    detected: Option<&'static [u8]>,
    cursor: Cursor,
    headers: Headers,
    header: bool,
    root: Option<ArrayId>,
    record: Record,
    active: bool,
    field: KBytes,
    units: u64,
    decimal: Decimal,
    pending: Option<(bool, PrintfFloatScan)>,
}

impl CsvReader {
    pub(crate) fn new(doc: &Doc<'_>) -> Self {
        let budget = doc.values.budget();
        Self {
            left: 0, right: 0, trimmed: false,
            sample: Sample::default(), detected: None, cursor: Cursor::default(),
            headers: Headers::new(budget), header: doc.options.csv_header,
            root: None, record: Record::default(), active: false,
            field: KBytes::new_in(budget), units: 0,
            decimal: Decimal::Start, pending: None,
        }
    }

    fn begin(&mut self, doc: &mut Doc<'_>) -> Result<(), QueryFail> {
        // Count physical records, including the header. Reserve the full
        // object width here even when the input omits its last columns.
        doc.csv_row()?;
        doc.csv_cells(self.headers.keys.len().max(1) as u64)?;
        if self.root.is_none() {
            doc.meter.depth(1)?;
            self.root = Some(doc.values.try_array()?);
        }
        if !self.header {
            doc.meter.depth(2)?;
            self.record.row = Some(if doc.options.csv_header {
                Value::Object(doc.values.try_object()?)
            } else {
                Value::Array(doc.values.try_array()?)
            });
        }
        self.active = true;
        Ok(())
    }

    fn finish(&mut self, doc: &mut Doc<'_>, end: bool, number: Option<f64>) -> Result<(), QueryFail> {
        if self.header {
            let key = intern(doc, &self.field, self.units)?;
            self.headers.add(key)?;
        } else {
            let value = typed(doc, &self.field, self.units, number)?;
            self.record.append(doc, &self.headers, value)?;
        }
        self.field.clear();
        self.units = 0;
        self.decimal = Decimal::Start;
        if end {
            if let (Some(root), Some(row)) = (self.root, self.record.row) {
                push(doc, root, row)?;
            }
            self.header = false;
            self.record = Record::default();
            self.active = false;
        } else if self.header || self.record.column >= self.headers.keys.len() {
            doc.csv_cells(1)?;
        }
        Ok(())
    }

    pub(crate) fn poll(&mut self, input: &[u8], doc: &mut Doc<'_>,
        mut should_yield: impl FnMut() -> bool) -> Result<Option<Value>, QueryFail> {
        while !should_yield() {
            // Trim the document once, leaving whitespace inside quotes intact.
            let remaining = |left, right| input.get(left..input.len().saturating_sub(right)).unwrap_or_default();
            let mut input = remaining(self.left, self.right);
            if !self.trimmed {
                doc.meter.charge(BYTE_CHUNK as u64)?;
                for _ in 0..BYTE_CHUNK {
                    if input.is_empty() { return Ok(Some(Value::Null)); }
                    if input.starts_with(BOM) { self.left += BOM.len(); }
                    else if input.first().is_some_and(u8::is_ascii_whitespace) { self.left += 1; }
                    else if input.ends_with(BOM) { self.right += BOM.len(); }
                    else if input.last().is_some_and(u8::is_ascii_whitespace) { self.right += 1; }
                    else { self.trimmed = true; break; }
                    input = remaining(self.left, self.right);
                }
                if !self.trimmed { continue; }
            }
            let explicit = match doc.options.csv_delimiter {
                None | Some(b"") => None,
                Some(b"\"") => Some(b",".as_slice()),
                other => other,
            };
            let Some(delimiter) = explicit.or(self.detected) else {
                self.detected = self.sample.step(input, doc.meter)?;
                continue;
            };
            if !self.header && self.headers.at < self.headers.keys.len() {
                self.headers.rename(doc, &mut self.field)?;
                continue;
            }
            if let Some((end, scan)) = &mut self.pending {
                doc.meter.charge(BYTE_CHUNK as u64)?;
                for _ in 0..BYTE_CHUNK {
                    if let Some(number) = scan.step(&self.field) {
                        let end = *end;
                        self.pending = None;
                        self.finish(doc, end, number)?;
                        break;
                    }
                }
                continue;
            }
            let start = self.cursor.pos;
            doc.meter.charge(BYTE_CHUNK as u64)?;
            if !self.active && start == input.len() {
                let id = match self.root {
                    Some(id) => id,
                    None => { doc.meter.depth(1)?; doc.values.try_array()? }
                };
                return Ok(Some(Value::Array(id)));
            }
            doc.meter.charge(BYTE_CHUNK as u64)?;
            for _ in 0..BYTE_CHUNK {
                let part = self.cursor.next(input, delimiter);
                // A lone empty field (even quoted) consumes no row or cell.
                // A separator commits the row, including its empty first cell.
                if !self.active {
                    match part {
                        Part::End => break,
                        Part::Skip => continue,
                        _ => self.begin(doc)?,
                    }
                }
                match part {
                    Part::Skip => {}
                    Part::Data(bytes, units) => {
                        if self.header && self.field.is_empty() && bytes == BOM { continue; }
                        self.units += u64::from(units);
                        doc.meter.string(self.units)?;
                        if let Some(&first) = bytes.first() {
                            self.decimal.feed(if bytes == BOM { b' ' } else { first });
                        }
                        self.field.try_extend_from_slice(bytes)?;
                    }
                    part => {
                        let end = matches!(part, Part::End);
                        if !self.header && self.decimal.complete() {
                            self.pending = Some((end, PrintfFloatScan::default()));
                        } else {
                            self.finish(doc, end, None)?;
                        }
                        break;
                    }
                }
            }
        }
        Ok(None)
    }
}

/// Synchronous Y1 adapter. A fuel-aware frame can drive CsvReader directly.
pub(crate) fn read(input: &[u8], doc: &mut Doc<'_>) -> Result<Value, QueryFail> {
    let mut reader = CsvReader::new(doc);
    loop {
        if let Some(value) = reader.poll(input, doc, || false)? { return Ok(value); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::jq_core::{Caps, JsonMode, Next, Reader, Style, Writer};
    use crate::cmd::parts::y_format::{Csv, Format, Scan, Scanner};
    use crate::fiber::Fail;
    use crate::limits::Resolved;
    use crate::mem::{KChunks, LimitId};
    use crate::util::bytes_in;

    type Test<T = ()> = Result<T, &'static str>;

    fn budget() -> Test<Budget> {
        crate::mem::testing::reset(1 << 30);
        Budget::root(LimitId(40), 1 << 40).map_err(|_| "root budget")
    }

    fn meter(b: &Budget) -> Meter {
        Meter::new(Caps::of_limits(&Resolved::of_profile(0)), b)
    }

    fn field(values: &mut Values, obj: Value, key: &[u8]) -> Test<Value> {
        let Value::Object(id) = obj else { return Err("expected object") };
        let key = values.try_text(key, key.len() as u32).map_err(|_| "key")?;
        values.object_get(id, key).ok_or("missing field")
    }

    fn text<'a>(values: &'a mut Values, obj: Value, key: &[u8]) -> Test<&'a [u8]> {
        let Value::Text(id) = field(values, obj, key)? else { return Err("expected text") };
        Ok(values.text(id))
    }

    fn steps(src: &[u8], values: &mut Values, meter: &mut Meter) -> Test<Vec<Value>> {
        let mut reader = Reader::new(src, JsonMode::Single, values.budget()).map_err(|_| "reader")?;
        let Ok(Next::Item(root)) = reader.next(values, meter) else { return Err("fixture") };
        let Value::Array(id) = field(values, root, b"steps")? else { return Err("steps") };
        Ok(values.array(id).to_vec())
    }

    fn render(root: Value, doc: &mut Doc<'_>) -> Test<Vec<u8>> {
        let style = Style { compact: doc.options.flags.compact, ..Style::default() };
        let mut writer = Writer::new(style, doc.values.budget());
        let mut out = KChunks::new_in(doc.values.budget());
        loop {
            match writer.poll(root, doc.values, doc.meter, &mut out) {
                Ok(Next::Item(())) => continue,
                Ok(Next::End) => return Ok(out.chunks().flatten().copied().collect()),
                Err(_) => return Err("render"),
            }
        }
    }

    fn replay(case: &[u8], snap: &[u8]) -> Test {
        let b = budget()?;
        let mut fixtures = Values::new_in(&b);
        let inputs = steps(case, &mut fixtures, &mut meter(&b))?;
        let outputs = steps(snap, &mut fixtures, &mut meter(&b))?;
        if inputs.len() != outputs.len() { return Err("step count"); }
        for (step, expected) in inputs.into_iter().zip(outputs) {
            let script = text(&mut fixtures, step, b"script")?;
            let mut args = Vec::new();
            for word in script.split(|&c| c == b' ').skip(1) {
                // The only quoted argument in these fixtures is --csv-delimiter='|'.
                let bytes: Vec<_> = word.iter().copied().filter(|&c| c != b'\'').collect();
                args.push(bytes_in(&bytes, &b).map_err(|_| "argument")?);
            }
            let mut m = meter(&b);
            let (status, stdout, stderr) = match Scanner::default().poll(&args, &mut m, || false) {
                Ok(Scan::Ready(o)) if o.input == Format::Csv && o.output == Format::Json => {
                    let mut values = Values::new_in(&b);
                    let mut csv = Csv::new(&Resolved::of_profile(0));
                    let mut doc = Doc { options: &o, values: &mut values, meter: &mut m, csv: &mut csv };
                    let input = text(&mut fixtures, step, b"stdin")?;
                    let read: crate::cmd::parts::y_format::Read = read;
                    let root = read(input, &mut doc).map_err(|_| "CSV input")?;
                    (0, render(root, &mut doc)?, Vec::new())
                }
                Ok(Scan::Error(code, parts)) => (code, Vec::new(), parts.concat()),
                _ => return Err("options"),
            };
            if field(&mut fixtures, expected, b"exitCode")? != Value::Num(f64::from(status))
                || text(&mut fixtures, expected, b"stdout")? != stdout
                || text(&mut fixtures, expected, b"stderr")? != stderr {
                return Err("recorded CSV result");
            }
        }
        Ok(())
    }

    #[test]
    fn pinned_csv() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b3-s2/03-csv.case.json"),
            include_bytes!("../../../../test/cases/l15b3-s2/03-csv.snap.json"))
    }

    #[test]
    fn pinned_options() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b3-s2/04-options.case.json"),
            include_bytes!("../../../../test/cases/l15b3-s2/04-options.snap.json"))
    }

    // Each poll after the zero-fuel probe gets one tick. The same input
    // must complete even if every chunk boundary suspends the reader.
    fn run(input: &[u8], header: bool, limits: &[(&str, u64)]) -> Test<Vec<u8>> {
        run_with(input, header, limits, None)
    }

    fn run_with(input: &[u8], header: bool, limits: &[(&str, u64)], delimiter: Option<&[u8]>) -> Test<Vec<u8>> {
        let b = budget()?;
        let Ok(Scan::Ready(mut options)) = Scanner::default().poll(&[], &mut meter(&b), || false)
            else { return Err("defaults") };
        options.csv_header = header;
        options.csv_delimiter = delimiter;
        options.flags.compact = true;
        let mut lim = Resolved::of_profile(0);
        for &(key, value) in limits {
            if !lim.set(key, value) { return Err("limit name"); }
        }
        let mut csv = Csv::new(&lim);
        let mut values = Values::new_in(&b);
        let mut m = Meter::new(Caps::of_limits(&lim), &b);
        let mut doc = Doc { options: &options, values: &mut values, meter: &mut m, csv: &mut csv };
        let mut reader = CsvReader::new(&doc);
        if !matches!(reader.poll(input, &mut doc, || true), Ok(None)) { return Err("zero fuel"); }
        for _ in 0..input.len() * 6 + 16 {
            let mut spent = false;
            match reader.poll(input, &mut doc, || core::mem::replace(&mut spent, true)) {
                Ok(None) => continue,
                Ok(Some(root)) => {
                    *doc.meter = meter(&b);
                    return render(root, &mut doc);
                }
                Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) => return Err(limit),
                Err(_) => return Err("unexpected failure"),
            }
        }
        Err("stalled reader")
    }

    #[test]
    fn quoted_delimiters_and_collision_free_suffixes() -> Test {
        let input = b"\xef\xbb\xbfa;a;a_1;a\r\n\"1,2,3\";\"a\"\"b\";\"c\r\nd\";false\r\n\r\n";
        let json = br#"[{"a":"1,2,3","a_2":"a\"b","a_1":"c\r\nd","a_3":false}]"#;
        if run(input, true, &[])?.trim_ascii_end() != json { return Err("headers or quoting"); }
        let input = b"a\tb\n-0.5\t\"2e3\"\n1\t\tfalse\ttext\n";
        let json = br#"[{"a":-0.5,"b":2000},{"a":1,"b":null,"__parsed_extra":[false,"text"]}]"#;
        if run(input, true, &[])?.trim_ascii_end() != json { return Err("typed cells"); }
        Ok(())
    }

    #[test]
    fn record_endings_and_empty_fields() -> Test {
        for input in [b"a,b\r1,2\r\r3,4\r".as_slice(), b"a,b\r\n1,2\r3,4\n"] {
            if run(input, true, &[])?.trim_ascii_end() != br#"[{"a":1,"b":2},{"a":3,"b":4}]"# {
                return Err("record endings");
            }
        }
        let input = b"a;b\r\"\"\r\"\";x\r\"\"\r";
        let result = run(input, true, &[("maxCsvRows", 2), ("maxCsvCells", 4)])?;
        if result.trim_ascii_end() != br#"[{"a":null,"b":"x"}]"# { return Err("empty record"); }
        if run(b"a\n\"\"\n1\n", true, &[])?.trim_ascii_end() != br#"[{"a":1}]"# {
            return Err("quoted blank line");
        }
        Ok(())
    }

    #[test]
    fn bom_and_document_whitespace() -> Test {
        let input = " \u{feff}\u{feff} a ,\"\u{feff}b\",\" c \"\n\u{feff}1,2\u{feff}, x \u{feff}\n";
        if run(input.as_bytes(), true, &[])?.trim_ascii_end() != br#"[{"a ":1,"b":2," c ":" x"}]"# {
            return Err("document edges or header");
        }
        let input = "a,b\n\u{feff}true,\u{feff}x\n1,\u{feff}2";
        let json = "[{\"a\":\"\u{feff}true\",\"b\":\"\u{feff}x\"},{\"a\":1,\"b\":2}]";
        if run(input.as_bytes(), true, &[])?.trim_ascii_end() != json.as_bytes() {
            return Err("cell BOM");
        }
        if run(&vec![b' '; 9000], true, &[])? != b"null\n" { return Err("blank document"); }
        Ok(())
    }

    #[test]
    fn sample_data_widths_across_chunks() -> Test {
        let data = b"a,b\n1;2;3;4\n5;6;7;8\n";
        let json = br#"[{"a,b":1,"__parsed_extra":[2,3,4]},{"a,b":5,"__parsed_extra":[6,7,8]}]"#;
        if run(data, true, &[])?.trim_ascii_end() != json { return Err("semicolon data"); }
        let data = b"a;b;c\n1,2\n3,4\n";
        let json = br#"[{"a;b;c":1,"__parsed_extra":[2]},{"a;b;c":3,"__parsed_extra":[4]}]"#;
        if run(data, true, &[])?.trim_ascii_end() != json { return Err("comma data"); }
        let long = vec![b'x'; 20_000];
        let data = [long.as_slice(), b";b\n1;2\n"].concat();
        if !run(&data, true, &[])?.ends_with(b"\":1,\"b\":2}]\n") { return Err("long header"); }
        let data = [b"h\n".as_slice(), &long, b";b\n1;2\n"].concat();
        if !run(&data, true, &[])?.ends_with(b";b\"},{\"h\":\"1;2\"}]\n") { return Err("sparse data"); }
        Ok(())
    }

    #[test]
    fn explicit_delimiters() -> Test {
        let long = vec![b'#'; BYTE_CHUNK * 2 + 1];
        for sep in [b"abcde".as_slice(), b"abcdef", b"||", "—".as_bytes(), &long] {
            let data = [b"a".as_slice(), sep, b"b\n1", sep, b"2"].concat();
            if run_with(&data, true, &[], Some(sep))?.trim_ascii_end() != br#"[{"a":1,"b":2}]"# {
                return Err("explicit delimiter");
            }
        }
        let data = run_with(b"a\"b\n1\"2\n", true, &[], Some(b"\""))?;
        if data.trim_ascii_end() != br#"[{"a\"b":"1\"2"}]"# { return Err("quote delimiter"); }
        let data = run_with(b"a;b\n1;2\n", true, &[], Some(b""))?;
        if data.trim_ascii_end() != br#"[{"a":1,"b":2}]"# { return Err("empty delimiter"); }
        Ok(())
    }

    #[test]
    fn closing_quote_must_reach_a_boundary() -> Test {
        for (data, json) in [
            ("\"x\"y", r#"[{"a":"x\"y"}]"#),
            ("\"x\" ,2", r#"[{"a":"x","b":2}]"#),
            ("\"a\"x,2", r#"[{"a":"a\"x,2"}]"#),
            ("\"x\"y\"z", r#"[{"a":"x\"y\"z"}]"#),
            ("\"42\"x", r#"[{"a":"42\"x"}]"#),
            ("\"a\"\"", r#"[{"a":"a\"\""}]"#),
            ("\"a\"\"\n\"", r#"[{"a":"a\"\n"}]"#),
        ] {
            let input = [b"a,b\n".as_slice(), data.as_bytes(), b"\n"].concat();
            if run(&input, true, &[])?.trim_ascii_end() != json.as_bytes() { return Err(data); }
        }
        let input = [b"a;b\n\"x\"".as_slice(), &vec![b' '; 9000], b";2"].concat();
        if run(&input, true, &[])?.trim_ascii_end() != br#"[{"a":"x","b":2}]"# {
            return Err("padding across chunks");
        }
        Ok(())
    }

    #[test]
    fn headerless_and_binary() -> Test {
        let result = run(b"n,x\n1,2\n", false, &[("maxCsvRows", 2), ("maxCsvCells", 4)])?;
        if result != b"[[\"n\",\"x\"],[1,2]]\n" { return Err("headerless rows"); }
        let result = run(b"x\n\xff\0$(false)\n", true, &[])?;
        if result != "[{\"x\":\"�\\u0000$(false)\"}]\n".as_bytes() { return Err("binary"); }
        Ok(())
    }

    fn boundary(input: &[u8], name: &'static str, needed: u64) -> Test {
        run(input, true, &[(name, needed)])?;
        if run(input, true, &[(name, needed - 1)]) != Err(name) { return Err("one over cap"); }
        Ok(())
    }

    #[test]
    fn reserve_missing_and_extra_fields() -> Test {
        let input = b"a,b,c\n1\n2,3,4,5,6\n\n";
        boundary(input, "maxCsvRows", 3)?;
        boundary(input, "maxCsvCells", 11)?;
        boundary(input, "maxQueryDepth", 3)?;
        boundary(input, "maxArrayElements", 2)?;
        boundary(input, "maxQueryElements", 9)?;
        boundary(b"a,b\n", "maxCsvCells", 2)?;
        if run(input, true, &[("maxWorkUnits", 1)]) != Err("maxWorkUnits") {
            return Err("sampling work");
        }
        Ok(())
    }

    #[test]
    fn long_numeric_fields_resume_without_accepting_prefixes() -> Test {
        let mut input = b"a,b,c,d,e\n".to_vec();
        input.extend(vec![b'0'; BYTE_CHUNK * 16]);
        input.extend_from_slice(b"42,1e+,0x10,.25, 1E-1 ");
        if run(&input, true, &[])?.trim_ascii_end()
            != br#"[{"a":42,"b":"1e+","c":"0x10","d":0.25,"e":0.1}]"# {
            return Err("decimal syntax or resume");
        }
        Ok(())
    }

    #[test]
    fn wide_rows_and_long_quoted_cells() -> Test {
        let wide = [b"a\n".as_slice(), &vec![b','; 1024]].concat();
        boundary(&wide, "maxCsvCells", 1026)?;
        let quoted = [b"a\n\"".as_slice(), &vec![b'x'; 9000], b"\"\"\n\""].concat();
        boundary(&quoted, "maxStringLength", 9002)?;
        boundary(&quoted, "maxCsvCells", 2)?;
        if run(&quoted, true, &[])?.len() != 9015 { return Err("long field length"); }
        Ok(())
    }

    #[test]
    fn cancellation_drops_partial_field_and_document() -> Test {
        let b = budget()?;
        let before = b.used();
        {
            let Ok(Scan::Ready(options)) = Scanner::default().poll(&[], &mut meter(&b), || false)
                else { return Err("defaults") };
            let mut csv = Csv::new(&Resolved::of_profile(0));
            let mut values = Values::new_in(&b);
            let mut m = meter(&b);
            let mut doc = Doc { options: &options, values: &mut values, meter: &mut m, csv: &mut csv };
            let input = [b"a,b\n1,\"".as_slice(), &vec![b'x'; 4096]].concat();
            let mut reader = CsvReader::new(&doc);
            for _ in 0..input.len() {
                let mut spent = false;
                let result = reader.poll(&input, &mut doc, || core::mem::replace(&mut spent, true));
                if !matches!(result, Ok(None)) { return Err("expected suspension"); }
                if reader.field.len() >= BYTE_CHUNK { break; }
            }
            if !(BYTE_CHUNK..2 * BYTE_CHUNK).contains(&reader.field.len()) {
                return Err("quoted field did not suspend");
            }
        }
        if b.used() != before { return Err("cancelled reader retained memory"); }
        Ok(())
    }
}
