//! L15b-2 X3. One TOML right-hand side in the shared jq arena.
use super::y_format::Doc;
use crate::cmd::jq_core::{ArrayId, Meter, ObjectId, QueryFail, TextId, Value};
use crate::cmd::support;
use crate::mem::{Budget, KBytes, KMap, KVec, MemError};
use crate::num::PrintfFloatScan;

fn boundary(byte: Option<&u8>) -> bool {
    matches!(byte, None | Some(b' ' | b'\t' | b'\r' | b'\n' | b',' | b']' | b'}' | b'#'))
}

// A TOML digit separator must sit between digits of the same component.
// Validate as we scan, then feed the compact decimal to the kernel converter.
#[derive(Default)]
struct Number {
    radix: u32,
    integer: f64,
    zero: bool,
    fraction: bool,
    exponent: bool,
    digit: bool,
    convert: PrintfFloatScan,
}

impl Number {
    fn start(src: &[u8]) -> (Self, usize) {
        let radix = match src {
            [b'0', b'x', ..] => 16,
            [b'0', b'b', ..] => 2,
            [b'0', b'o', ..] => 8,
            _ => 10,
        };
        (Self { radix, ..Self::default() }, if radix == 10 { 0 } else { 2 })
    }

    fn take(&mut self, b: u8, next: Option<&u8>, buf: &mut KBytes) -> Result<bool, MemError> {
        if b == b'_' && self.digit {
            self.digit = false;
            return Ok(next.is_some_and(|&c| char::from(c).is_digit(self.radix)));
        }
        if self.radix != 10 {
            let Some(n) = char::from(b).to_digit(self.radix) else { return Ok(false) };
            self.integer = self.integer * f64::from(self.radix) + f64::from(n);
            self.digit = true;
            return Ok(true);
        }
        match b {
            b'+' | b'-' if buf.is_empty() || matches!(buf.as_slice().last(), Some(b'e' | b'E')) => {}
            b'.' if self.digit && !self.fraction && !self.exponent => self.fraction = true,
            b'e' | b'E' if self.digit && !self.exponent => self.exponent = true,
            b'0'..=b'9' if !self.fraction && !self.exponent => {
                if self.zero { return Ok(false); }
                self.zero = b == b'0' && matches!(buf.as_slice(), [] | [b'+' | b'-']);
            }
            b'0'..=b'9' => {}
            _ => return Ok(false),
        }
        buf.try_push(b)?;
        self.digit = b.is_ascii_digit();
        Ok(true)
    }

    fn step(&mut self, decimal: &[u8]) -> Option<Option<f64>> {
        if !self.digit { return Some(None); }
        if self.radix != 10 { return Some(Some(self.integer)); }
        self.convert.step(decimal)
    }
}

fn literal(src: &[u8]) -> Option<(Value, usize)> {
    let (value, n) = if src.starts_with(b"true") {
        (Value::Bool(true), 4)
    } else if src.starts_with(b"false") {
        (Value::Bool(false), 5)
    } else {
        let sign = usize::from(matches!(src.first(), Some(b'+' | b'-')));
        let num = match src.get(sign..sign + 3)? {
            b"inf" if src.first() == Some(&b'-') => f64::NEG_INFINITY,
            b"inf" => f64::INFINITY,
            b"nan" => f64::NAN,
            _ => return None,
        };
        (Value::Num(num), sign + 3)
    };
    boundary(src.get(n)).then_some((value, n))
}

fn local_date(src: &[u8]) -> bool {
    let Some(day) = src.get(..10) else { return false };
    day.get(4) == Some(&b'-') && day.get(7) == Some(&b'-') && boundary(src.get(10))
        && support::date_parse::parse_date_ms(day, 0).is_some()
}

#[derive(Clone, Copy)]
struct Quoted {
    quote: u8,
    triple: bool,
    // A line-ending backslash trims whitespace through at least one newline.
    folding: bool,
    newline: bool,
}

enum Piece {
    More(usize),
    Char(char, usize),
    End(usize),
}

impl Quoted {
    fn start(src: &[u8], quote: u8) -> (Self, usize) {
        let triple = src.starts_with(&[quote; 3]);
        let n = if !triple { 1 } else {
            match src.get(3..) {
                Some([b'\r', b'\n', ..]) => 5,
                Some([b'\n', ..]) => 4,
                _ => 3,
            }
        };
        (Self { quote, triple, folding: false, newline: false }, n)
    }

    fn piece(&mut self, src: &[u8]) -> Option<Piece> {
        use Piece::*;
        let &b = src.first()?;
        let newline = match src {
            [b'\r', b'\n', ..] => 2,
            [b'\n', ..] => 1,
            _ => 0,
        };
        if self.folding {
            if newline > 0 {
                self.newline = true;
                return Some(More(newline));
            }
            if matches!(b, b' ' | b'\t') { return Some(More(1)); }
            if !self.newline { return None; }
            self.folding = false;
        }
        if b == self.quote {
            if !self.triple { return Some(End(1)); }
            // Four or five closing quotes contribute one or two literal quotes.
            let run = src.iter().take(6).take_while(|&&c| c == b).count();
            return match run {
                3 => Some(End(3)),
                6 => None,
                _ => Some(Char(char::from(b), 1)),
            };
        }
        if newline > 0 { return self.triple.then_some(Char('\n', newline)); }
        if b == b'\\' && self.quote == b'"' {
            let c = match src.get(1)? {
                b' ' | b'\t' | b'\n' | b'\r' if self.triple => {
                    self.folding = true;
                    self.newline = false;
                    return Some(More(1));
                }
                b'b' => '\u{8}',
                b't' => '\t',
                b'n' => '\n',
                b'f' => '\u{c}',
                b'r' => '\r',
                b'"' => '"',
                b'\\' => '\\',
                code @ (b'u' | b'U') => {
                    let end = if *code == b'u' { 6 } else { 10 };
                    let mut cp = 0;
                    for &digit in src.get(2..end)? {
                        cp = (cp << 4) | char::from(digit).to_digit(16)?;
                    }
                    return Some(Char(char::from_u32(cp)?, end));
                }
                _ => return None,
            };
            return Some(Char(c, 2));
        }
        if (b < 32 && b != b'\t') || b == 127 { return None; }
        let n = support::utf8::next_char_len(src.get(..4).unwrap_or(src));
        let ch = core::str::from_utf8(src.get(..n)?).ok()?.chars().next()?;
        Some(Char(ch, n))
    }
}

fn append(buf: &mut KBytes, units: &mut u32, ch: char, meter: &Meter) -> Result<(), QueryFail> {
    let next = units.checked_add(ch.len_utf16() as u32).ok_or(MemError::Overflow)?;
    meter.string(u64::from(next))?;
    support::push_cp_utf8(buf, u32::from(ch))?;
    *units = next;
    Ok(())
}

pub(crate) const REDEFINED: &[u8] = b"trying to redefine an already defined table or value";
const INVALID: &[u8] = b"invalid value";

#[derive(Clone, Copy)]
enum Frame {
    Array(ArrayId),
    Table { root: ObjectId, parent: ObjectId, key: Option<TextId>, level: u64 },
}

#[derive(Clone, Copy)]
enum Mode {
    Start,
    Key(bool), // Can close an empty table here.
    Equals(TextId),
    Bare,
    String(Quoted, bool),
    Numeric,
    After,
    Complete(Value),
    Bad(&'static [u8]),
}

/// Keep the cursor and arena IDs across polls. The caller supplies the same
/// source and Doc each time and can cancel by discarding the invocation.
pub(crate) struct Scanner {
    pos: usize,
    start: usize,
    depth: u64,
    stack: KVec<Frame>,
    implicit: KMap<ObjectId, bool>,
    mode: Mode,
    comment: bool,
    buf: KBytes,
    units: u32,
    number: Number,
}

impl Scanner {
    pub(crate) fn new(offset: usize, depth: u64, budget: &Budget) -> Self {
        Self {
            pos: offset, start: offset, depth, stack: KVec::new_in(budget),
            implicit: KMap::new_in(budget), mode: Mode::Start, comment: false,
            buf: KBytes::new_in(budget), units: 0, number: Number::default(),
        }
    }

    fn top(&self) -> Option<Frame> {
        self.stack.as_slice().last().copied()
    }

    fn finish(&mut self, value: Value, doc: &mut Doc<'_>) -> Result<Mode, QueryFail> {
        match self.stack.as_mut_slice().last_mut() {
            None => return Ok(Mode::Complete(value)),
            Some(Frame::Array(id)) => {
                doc.meter.member(true, doc.values.array(*id).len())?;
                doc.values.try_push(*id, value)?;
            }
            Some(Frame::Table { root, parent, key, level }) => {
                let Some(k) = key.take() else { return Ok(Mode::Bad(INVALID)) };
                doc.meter.member(false, doc.values.object_len(*parent))?;
                doc.values.try_set(*parent, k, value)?;
                *parent = *root;
                self.depth = *level;
            }
        }
        Ok(Mode::After)
    }

    fn close(&mut self, doc: &mut Doc<'_>) -> Result<Mode, QueryFail> {
        let value = match self.stack.pop() {
            Some(Frame::Array(id)) => Value::Array(id),
            Some(Frame::Table { root, .. }) => Value::Object(root),
            None => return Ok(Mode::Bad(INVALID)),
        };
        self.depth = self.depth.saturating_sub(1);
        self.pos += 1;
        self.finish(value, doc)
    }

    fn bind(&mut self, id: TextId, sep: u8, doc: &mut Doc<'_>) -> Result<Mode, QueryFail> {
        let Some(Frame::Table { parent, key, .. }) = self.stack.as_mut_slice().last_mut()
            else { return Ok(Mode::Bad(INVALID)) };
        doc.meter.charge(1)?;
        let prev = doc.values.object_get(*parent, id);
        match sep {
            b'=' if prev.is_none() => {
                *key = Some(id);
                self.pos += 1;
                return Ok(Mode::Start);
            }
            b'.' => {
                self.depth += 1;
                doc.meter.depth(self.depth)?;
                let child = match prev {
                    None => {
                        doc.meter.member(false, doc.values.object_len(*parent))?;
                        let child = doc.values.try_object()?;
                        self.implicit.try_insert(child, true)?;
                        doc.values.try_set(*parent, id, Value::Object(child))?;
                        child
                    }
                    Some(Value::Object(child)) if self.implicit.get(&child).is_some() => child,
                    _ => { self.pos = self.start; return Ok(Mode::Bad(REDEFINED)); }
                };
                *parent = child;
                self.pos += 1;
                return Ok(Mode::Key(false));
            }
            b'=' => {}
            _ => return Ok(Mode::Bad(INVALID)),
        }
        self.pos = self.start;
        Ok(Mode::Bad(REDEFINED))
    }
}

impl Scanner {
    fn begin(&mut self, src: &[u8], key: bool, doc: &mut Doc<'_>) -> Result<Mode, QueryFail> {
        self.start = self.pos;
        self.buf.clear();
        self.units = 0;
        match src.first() {
            Some(&quote @ (b'\'' | b'"')) => {
                let (q, n) = Quoted::start(src, quote);
                if key && q.triple { return Ok(Mode::Bad(INVALID)); }
                self.pos += n;
                Ok(Mode::String(q, key))
            }
            _ if key => Ok(Mode::Bare),
            Some(b'[' | b'{') => {
                self.depth += 1;
                doc.meter.depth(self.depth)?;
                self.pos += 1;
                if src.first() == Some(&b'[') {
                    self.stack.try_push(Frame::Array(doc.values.try_array()?))?;
                    Ok(Mode::Start)
                } else {
                    let root = doc.values.try_object()?;
                    self.stack.try_push(Frame::Table { root, parent: root, level: self.depth, key: None })?;
                    Ok(Mode::Key(true))
                }
            }
            _ if local_date(src) => {
                doc.meter.depth(self.depth + 1)?;
                self.pos += 10;
                self.finish(Value::Object(doc.values.try_object()?), doc)
            }
            _ => {
                if let Some((value, n)) = literal(src) {
                    self.pos += n;
                    return self.finish(value, doc);
                }
                let (number, n) = Number::start(src);
                self.number = number;
                self.pos += n;
                Ok(Mode::Numeric)
            }
        }
    }

    fn text(&mut self, key: bool, doc: &mut Doc<'_>) -> Result<Mode, QueryFail> {
        doc.meter.charge(self.buf.len() as u64)?;
        let id = doc.values.try_text(self.buf.as_slice(), self.units)?;
        if key { return Ok(Mode::Equals(id)); }
        self.finish(Value::Text(id), doc)
    }

    fn step(&mut self, src: &[u8], doc: &mut Doc<'_>) -> Result<Mode, QueryFail> {
        use Mode::*;
        let b = src.first().copied();
        match self.mode {
            Numeric => {
                if boundary(src.first()) {
                    match self.number.step(self.buf.as_slice()) {
                        Some(Some(n)) => return self.finish(Value::Num(n), doc),
                        None => return Ok(Numeric),
                        Some(None) => {}
                    }
                } else if let Some(c) = b {
                    if self.number.take(c, src.get(1), &mut self.buf)? {
                        self.pos += 1;
                        return Ok(Numeric);
                    }
                }
                self.pos = self.start;
                return Ok(Bad(INVALID));
            }
            String(mut q, key) => {
                match q.piece(src) {
                    Some(Piece::End(n)) => {
                        self.pos += n;
                        return self.text(key, doc);
                    }
                    Some(Piece::More(n)) => self.pos += n,
                    Some(Piece::Char(c, n)) => {
                        append(&mut self.buf, &mut self.units, c, doc.meter)?;
                        self.pos += n;
                    }
                    None => return Ok(Bad(INVALID)),
                }
                return Ok(String(q, key));
            }
            Bare => {
                if let Some(c) = b.filter(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')) {
                    append(&mut self.buf, &mut self.units, char::from(c), doc.meter)?;
                    self.pos += 1;
                    return Ok(Bare);
                }
                if self.buf.is_empty() { return Ok(Bad(INVALID)); }
                return self.text(true, doc);
            }
            _ => {}
        }
        let Some(c) = b else { return Ok(Bad(INVALID)) };
        let array = matches!(self.top(), Some(Frame::Array(_)));
        if array && c == b'#' { self.comment = true; }
        if c == b'\n' { self.comment = false; }
        if self.comment || matches!(c, b' ' | b'\t')
            || (array && (c == b'\n' || src.starts_with(b"\r\n"))) {
            self.pos += 1;
            return Ok(self.mode);
        }
        match self.mode {
            Start | After if array && c == b']' => self.close(doc),
            Key(true) | After if !array && c == b'}' => self.close(doc),
            Start => self.begin(src, false, doc),
            Key(_) => self.begin(src, true, doc),
            Equals(id) => self.bind(id, c, doc),
            After if c == b',' => {
                self.pos += 1;
                Ok(if array { Start } else { Key(false) })
            }
            _ => Ok(Bad(INVALID)),
        }
    }
}

pub(crate) enum Scan {
    Yield,
    Ready(Value, usize),
    Invalid(usize, &'static [u8]),
}

impl Scanner {
    /// Reserve work before each batch of bounded transitions. Returning a
    /// syntax position lets the document reader defer rendering until needed.
    pub(crate) fn poll(&mut self, source: &[u8], doc: &mut Doc<'_>,
        mut should_yield: impl FnMut() -> bool) -> Result<Scan, QueryFail> {
        while !should_yield() {
            doc.meter.charge(1)?;
            for _ in 0..16 {
                let Some(src) = source.get(self.pos..) else {
                    return Ok(Scan::Invalid(source.len(), INVALID));
                };
                self.mode = self.step(src, doc)?;
                match self.mode {
                    Mode::Complete(v) => return Ok(Scan::Ready(v, self.pos)),
                    Mode::Bad(reason) => return Ok(Scan::Invalid(self.pos, reason)),
                    _ => {}
                }
            }
        }
        Ok(Scan::Yield)
    }
}

/// Leave the first byte after the value (including whitespace or a comment)
/// to the document reader. Use Scanner::new with the parent's depth when nested.
pub(crate) fn value_at(source: &[u8], offset: usize, doc: &mut Doc<'_>)
    -> Result<(Value, usize), QueryFail> {
    let mut scanner = Scanner::new(offset, 0, doc.values.budget());
    loop {
        match scanner.poll(source, doc, || false)? {
            Scan::Ready(value, end) => return Ok((value, end)),
            Scan::Invalid(pos, reason) => return Err(error_at(source, pos, reason, doc)),
            Scan::Yield => {}
        }
    }
}

/// The command supplies "yq: parse error: " and the final newline. Include
/// the lines immediately before and after the offending line, when present.
pub(crate) fn error_at(source: &[u8], pos: usize, reason: &[u8], doc: &mut Doc<'_>) -> QueryFail {
    fn build(src: &[u8], pos: usize, reason: &[u8], doc: &mut Doc<'_>) -> Result<KBytes, QueryFail> {
        doc.meter.charge(src.len() as u64)?;
        let prefix = src.get(..pos).unwrap_or(src);
        let mut lines = prefix.split(|&b| b == b'\n').rev();
        let col = lines.next().unwrap_or_default();
        let prev = lines.next();
        let line = prefix.iter().filter(|&&b| b == b'\n').count() as u64 + 1;
        let first = line - u64::from(prev.is_some());
        let start = prefix.len() - col.len() - prev.map_or(0, |s| s.len() + 1);
        let mut out = KBytes::new_in(doc.values.budget());
        let mut put = |bytes: &[u8]| -> Result<(), QueryFail> {
            doc.meter.charge(bytes.len() as u64)?;
            doc.meter.string(out.len() as u64 + bytes.len() as u64)?;
            out.try_extend_from_slice(bytes)?;
            Ok(())
        };
        put(b"Invalid TOML document: ")?;
        put(reason)?;
        put(b"\n\n")?;
        let excerpt = src.get(start..).unwrap_or_default().split(|&b| b == b'\n');
        for (num, text) in (first..=line + 1).zip(excerpt) {
            let mut buf = [0; 20];
            let digits = support::fmt_u64(num, &mut buf);
            put(digits)?;
            put(b":  ")?;
            put(text.strip_suffix(b"\r").unwrap_or(text))?;
            put(b"\n")?;
            if num == line {
                let mut spaces = support::utf8::utf16_len(col) + digits.len() as u64 + 3;
                while spaces > 0 {
                    let n = spaces.min(64);
                    put([b' '; 64].get(..n as usize).unwrap_or_default())?;
                    spaces -= n;
                }
                put(b"^\n")?;
            }
        }
        Ok(out)
    }
    match build(source, pos, reason, doc) {
        Ok(text) => QueryFail::Parse(text),
        Err(fail) => fail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::y_format::{self, Csv};
    use crate::cmd::jq_core::{Caps, JsonMode, Next, Reader, Style, Values, Writer};
    use crate::limits::Resolved;
    use crate::mem::{KChunks, LimitId};

    type Test<T = ()> = Result<T, &'static str>;

    fn run(test: impl FnOnce(&mut Doc<'_>) -> Test) -> Test {
        crate::mem::testing::reset(1 << 30);
        let b = Budget::root(LimitId(40), 1 << 30).map_err(|_| "budget")?;
        let limits = Resolved::of_profile(0);
        let mut meter = Meter::new(Caps::of_limits(&limits), &b);
        let mut scan = y_format::Scanner::default();
        let Ok(y_format::Scan::Ready(options)) = scan.poll(&[], &mut meter, || false)
            else { return Err("options") };
        test(&mut Doc { options: &options, values: &mut Values::new_in(&b),
            meter: &mut meter, csv: &mut Csv::new(&limits) })
    }

    fn json(root: Value, doc: &mut Doc<'_>) -> Test<Vec<u8>> {
        let mut out = KChunks::new_in(doc.values.budget());
        let mut writer = Writer::new(Style { compact: true, ..Style::default() }, doc.values.budget());
        let Ok(Next::End) = writer.poll(root, doc.values, doc.meter, &mut out)
            else { return Err("render") };
        let mut buf = vec![0; out.len() as usize];
        out.read_at(0, &mut buf);
        Ok(buf)
    }

    fn field(doc: &mut Doc<'_>, obj: Value, name: &[u8]) -> Test<Value> {
        let Value::Object(id) = obj else { return Err("fixture object") };
        let key = doc.values.try_text(name, name.len() as u32).map_err(|_| "key")?;
        doc.values.object_get(id, key).ok_or("missing field")
    }

    fn bytes(doc: &mut Doc<'_>, obj: Value, name: &[u8]) -> Test<Vec<u8>> {
        let Value::Text(id) = field(doc, obj, name)? else { return Err("fixture text") };
        Ok(doc.values.text(id).to_vec())
    }

    fn steps(src: &[u8], doc: &mut Doc<'_>) -> Test<Vec<Value>> {
        let mut reader = Reader::new(src, JsonMode::Single, doc.values.budget()).map_err(|_| "JSON")?;
        let Ok(Next::Item(root)) = reader.next(doc.values, doc.meter) else { return Err("fixture") };
        let Value::Array(a) = field(doc, root, b"steps")? else { return Err("steps") };
        Ok(doc.values.array(a).to_vec())
    }

    // The fixture has simple one-byte keys. Only the test binds these names,
    // so X4 can exercise full document semantics independently.
    fn fixture(src: &[u8], doc: &mut Doc<'_>) -> Test<(i32, Vec<u8>)> {
        let root = doc.values.try_object().map_err(|_| "root")?;
        let mut at = 0;
        while let Some(&name) = src.get(at) {
            let key = doc.values.try_text(&[name], 1).map_err(|_| "name")?;
            let rhs = at + src.get(at..).and_then(|s| s.iter().position(|&c| c == b'=')).ok_or("rhs")? + 1;
            let error = match value_at(src, rhs, doc) {
                Ok((v, end)) if doc.values.object_get(root, key).is_none() => {
                    doc.values.try_set(root, key, v).map_err(|_| "insert")?;
                    at = src.get(end..).and_then(|s| s.iter().position(|&c| c == b'\n'))
                        .map_or(src.len(), |n| end + n + 1);
                    continue;
                }
                Ok(_) => error_at(src, at, REDEFINED, doc),
                Err(e) => e,
            };
            let QueryFail::Parse(detail) = error else { return Err("unexpected limit") };
            return Ok((5, [b"yq: parse error: ", detail.as_slice(), b"\n"].concat()));
        }
        Ok((0, json(Value::Object(root), doc)?))
    }

    #[test]
    fn recorded_values_and_error_positions() -> Test {
        run(|doc| {
            let input = steps(include_bytes!("../../../../test/cases/l15b2-s3/04-toml-values.case.json"), doc)?;
            let output = steps(include_bytes!("../../../../test/cases/l15b2-s3/04-toml-values.snap.json"), doc)?;
            if input.len() != 6 || output.len() != 6 { return Err("step count"); }
            for (step, snap) in input.into_iter().zip(output) {
                let src = bytes(doc, step, b"stdin")?;
                let (status, actual) = fixture(&src, doc)?;
                if field(doc, snap, b"exitCode")? != Value::Num(f64::from(status))
                    || bytes(doc, snap, if status == 0 { b"stdout" } else { b"stderr" })? != actual {
                    return Err("recorded TOML mismatch");
                }
            }
            Ok(())
        })
    }
}
