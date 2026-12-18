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

    fn take(&mut self, b: u8, buf: &mut KBytes, meter: &Meter) -> Result<bool, QueryFail> {
        if b == b'_' && self.digit {
            self.digit = false;
            return Ok(true);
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
        meter.string(buf.len() as u64 + 1)?;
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
    Some((value, n))
}

// The same two fields occur in clock times and UTC offsets.
fn hour_minute(src: &[u8], offset: bool) -> Option<usize> {
    let colon = src.get(2) == Some(&b':');
    if !offset && !colon { return None; }
    let end = if colon { 5 } else { 4 };
    (crate::util::parse_u64(src.get(..2)?)? < 24
        && crate::util::parse_u64(src.get(end - 2..end)?)? < 60).then_some(end)
}

const INVALID_DATE: &[u8] = b"invalid date";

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
    Bad(usize, &'static [u8]),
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
            let run = src.iter().take(5).take_while(|&&c| c == b).count();
            return match run {
                3..=5 => Some(End(run)),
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
                b'e' => '\u{1b}',
                b'b' => '\u{8}',
                b't' => '\t',
                b'n' => '\n',
                b'f' => '\u{c}',
                b'r' => '\r',
                b'"' => '"',
                b'\\' => '\\',
                code @ (b'x' | b'u' | b'U') => {
                    let end = match code { b'x' => 4, b'u' => 6, _ => 10 };
                    let mut cp = 0;
                    for i in 2..end {
                        let Some(d) = src.get(i).and_then(|&c| char::from(c).to_digit(16)) else {
                            return Some(Bad(i.min(src.len()), b"invalid non-hex character in unicode escape"));
                        };
                        cp = (cp << 4) | d;
                    }
                    let Some(ch) = char::from_u32(cp) else { return Some(Bad(0, b"invalid unicode escape")) };
                    return Some(Char(ch, end));
                }
                _ => return Some(Bad(1, b"unrecognised escape sequence")),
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
const INLINE_REDEFINED: &[u8] = b"trying to redefine an already defined value";
const INVALID: &[u8] = b"invalid value";

#[derive(Clone, Copy)]
enum Frame {
    Array(ArrayId),
    Table { root: ObjectId, parent: ObjectId, key: Option<TextId>, level: u64 },
}

#[derive(Clone, Copy)]
enum Mode {
    Start,
    Key(bool), // A closing brace is allowed except after a dot.
    Equals(TextId),
    Bare,
    String(Quoted, bool),
    Numeric,
    CompactOffset(usize),
    Fraction(bool), // Only a date-time can carry a UTC offset.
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
                self.depth = self.depth.checked_add(1).ok_or(MemError::Overflow)?;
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
                    _ => { self.pos = self.start; return Ok(Mode::Bad(INLINE_REDEFINED)); }
                };
                *parent = child;
                self.pos += 1;
                return Ok(Mode::Key(false));
            }
            b'=' => {}
            _ => return Ok(Mode::Bad(INVALID)),
        }
        self.pos = self.start;
        Ok(Mode::Bad(INLINE_REDEFINED))
    }
}

impl Scanner {
    fn date_end(&mut self, src: &[u8], zone: bool, doc: &mut Doc<'_>) -> Result<Mode, QueryFail> {
        if zone {
            match src {
                [b'Z' | b'z', ..] => self.pos += 1,
                [b'+' | b'-', rest @ ..] => {
                    let Some(n) = hour_minute(rest, true) else {
                        self.pos = self.start;
                        return Ok(Mode::Bad(INVALID_DATE));
                    };
                    self.pos += n + 1;
                    if n == 4 { return Ok(Mode::CompactOffset(0)); }
                }
                _ => {}
            }
        }
        doc.meter.depth(self.depth.checked_add(1).ok_or(MemError::Overflow)?)?;
        self.finish(Value::Object(doc.values.try_object()?), doc)
    }

    fn date(&mut self, mut src: &[u8], dated: bool, doc: &mut Doc<'_>) -> Result<Mode, QueryFail> {
        let mut n = 0;
        if dated {
            let Some((day, rest)) = src.split_at_checked(10) else { return Ok(Mode::Bad(INVALID_DATE)) };
            if support::date_parse::parse_date_ms(day, 0).is_none() { return Ok(Mode::Bad(INVALID_DATE)); }
            src = match rest {
                [b'T' | b't', tail @ ..] => tail,
                [b' ', tail @ ..] if tail.first().is_some_and(u8::is_ascii_digit) => tail,
                _ => {
                    self.pos += 10;
                    return self.date_end(rest, false, doc);
                }
            };
            if src.get(2) != Some(&b':') {
                return Ok(Mode::Bad(b"invalid date-time: time part is malformed"));
            }
            n = 11;
        }
        let Some(mut end) = hour_minute(src, false) else { return Ok(Mode::Bad(INVALID_DATE)) };
        if src.get(end) == Some(&b':') {
            if src.get(6..8).and_then(crate::util::parse_u64).is_none_or(|s| s >= 60) {
                return Ok(Mode::Bad(INVALID_DATE));
            }
            end = 8;
        }
        if src.get(end) == Some(&b'.') {
            if end != 8 || !src.get(9).is_some_and(u8::is_ascii_digit) {
                return Ok(Mode::Bad(INVALID_DATE));
            }
            self.pos += n + 9;
            return Ok(Mode::Fraction(dated));
        }
        self.pos += n + end;
        self.date_end(src.get(end..).unwrap_or_default(), dated, doc)
    }

    fn begin(&mut self, src: &[u8], key: bool, doc: &mut Doc<'_>) -> Result<Mode, QueryFail> {
        // Conflicts point at the first component of the repeated key.
        if !matches!(self.mode, Mode::Key(false)) { self.start = self.pos; }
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
                self.depth = self.depth.checked_add(1).ok_or(MemError::Overflow)?;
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
            Some(b'0'..=b'9') if src.get(2) == Some(&b':') => self.date(src, false, doc),
            Some(b'0'..=b'9') if src.get(4) == Some(&b'-') && src.get(7) == Some(&b'-')
                && src.get(..4).and_then(crate::util::parse_u64).is_some()
                => self.date(src, true, doc),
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
            // A colonless offset is accepted only at the trimmed end of the document.
            CompactOffset(n) => match src.get(n) {
                None => return self.date_end(src, false, doc),
                Some(c) if c.is_ascii_whitespace() => return Ok(CompactOffset(n + 1)),
                _ => { self.pos = self.start; return Ok(Bad(INVALID_DATE)); }
            },
            Fraction(dated) => {
                if !b.is_some_and(|c| c.is_ascii_digit()) { return self.date_end(src, dated, doc); }
                self.pos += 1;
                return Ok(self.mode);
            }
            Numeric => {
                if boundary(src.first()) {
                    match self.number.step(self.buf.as_slice()) {
                        Some(Some(n)) => {
                            if !self.number.fraction && !self.number.exponent
                                && n.abs() > crate::num::MAX_SAFE_INT_F64 {
                                self.pos = self.start;
                                return Ok(Bad(b"integer value cannot be represented losslessly"));
                            }
                            return self.finish(Value::Num(n), doc);
                        }
                        None => return Ok(Numeric),
                        Some(None) => {
                            if self.number.radix == 10 || self.pos > self.start + 2 { self.pos = self.start; }
                            return Ok(Bad(b"unfinished numeric value"));
                        }
                    }
                } else if let Some(c) = b {
                    if self.number.take(c, &mut self.buf, doc.meter)? {
                        self.pos += 1;
                        return Ok(Numeric);
                    }
                    if self.number.radix != 10 || !matches!(self.buf.as_slice(), [] | [b'+' | b'-']) {
                        if c == b'_' { return Ok(Bad(b"illegal underscore")); }
                        if self.number.zero && !self.number.fraction && !self.number.exponent {
                            self.pos = self.start;
                            return Ok(Bad(b"illegal leading zero"));
                        }
                        return Ok(Bad(b"illegal character in numeric literal"));
                    }
                }
                self.pos = self.start;
                return Ok(Bad(INVALID));
            }
            String(mut q, key) => {
                match q.piece(src) {
                    Some(Piece::Bad(n, reason)) => {
                        self.pos += n;
                        return Ok(Bad(reason));
                    }
                    Some(Piece::End(n)) => {
                        for _ in 3..n { append(&mut self.buf, &mut self.units, char::from(q.quote), doc.meter)?; }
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
        let missing: &[u8] = if matches!(self.mode, After) { b"expected comma or end of structure" }
            else { INVALID };
        let Some(c) = b else { return Ok(Bad(missing)) };
        let array = matches!(self.top(), Some(Frame::Array(_)));
        let layout = array || matches!(self.mode, Key(true) | After);
        if layout && c == b'#' { self.comment = true; }
        if c == b'\n' { self.comment = false; }
        if self.comment || matches!(c, b' ' | b'\t')
            || (layout && (c == b'\n' || src.starts_with(b"\r\n"))) {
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
                Ok(if array { Start } else { Key(true) })
            }
            _ => Ok(Bad(missing)),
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

    #[test]
    fn nested_values_and_escapes() -> Test {
        run(|doc| {
            let src = b"v= [ # skip\n{'a.b' = [0o17,0b1_1,-2.5e+1],a.b = true,a.c = false},\
                \"\"\"\r\nhi\\  \r\n   #\\t\\u03bb\\U0001F603\"\"\", '''\nraw\\n'''', +1_0.0_5,] # end";
            let (root, end) = value_at(src, 2, doc).map_err(|_| "nested")?;
            if src.get(end..) != Some(b" # end") { return Err("end byte"); }
            if json(root, doc)? != "[{\"a.b\":[15,3,-25],\"a\":{\"b\":true,\"c\":false}},\
                \"hi#\\tλ😃\",\"raw\\\\n'\",10.05]\n".as_bytes() { return Err("decoded values"); }
            Ok(())
        })
    }

    #[test]
    fn inline_layout() -> Test {
        run(|doc| {
            let src = b"[{b=1,},{b=1,\nc=2},{b=1 #c\n},{\r\n#x\r\nb=1,\r\n},{ #x\n},{k='#',}]";
            let (v, end) = value_at(src, 0, doc).map_err(|_| "inline layout")?;
            if end != src.len() || json(v, doc)? !=
                b"[{\"b\":1},{\"b\":1,\"c\":2},{\"b\":1},{\"b\":1},{},{\"k\":\"#\"}]\n" {
                return Err("inline entries");
            }
            Ok(())
        })
    }

    fn invalid(doc: &mut Doc<'_>, src: &[u8], pos: usize, reason: &[u8]) -> Test {
        let mut scan = Scanner::new(0, 0, doc.values.budget());
        match scan.poll(src, doc, || false) {
            Ok(Scan::Invalid(at, why)) if at == pos && why == reason => Ok(()),
            _ => Err("wrong TOML diagnostic or position"),
        }
    }

    #[test]
    fn inline_conflicts() -> Test {
        run(|doc| {
            for (src, pos) in [(b"{b=1,b=2}".as_slice(), 5), (b"{b.c=1,b=2}", 7),
                (b"{b={},b.c=2}", 6), (b"{b.c=1,b.c=2}", 7), (b"{b={c=1},b=2}", 9),
                (b"{a.b=1,a.b.c=2}", 7)] {
                invalid(doc, src, pos, b"trying to redefine an already defined value")?;
            }
            Ok(())
        })
    }

    #[test]
    fn lossless_integers() -> Test {
        run(|doc| {
            let src = b"[9007199254740991,-9007199254740991,0x1FFFFFFFFFFFFF,9007199254740993.0,1e400]";
            let (v, end) = value_at(src, 0, doc).map_err(|_| "integer boundary")?;
            if end != src.len() || json(v, doc)? !=
                b"[9007199254740991,-9007199254740991,9007199254740991,9007199254740992,null]\n" {
                return Err("integer or float conversion");
            }
            let reason = b"integer value cannot be represented losslessly";
            for src in [b"9007199254740992".as_slice(), b"-9007199254740992", b"+9_007_199_254_740_992",
                b"9223372036854775807", b"0x20000000000000", b"0x20000000000001", b"0xFFFFFFFFFFFFFFFF",
                b"0o400000000000000000", b"0b100000000000000000000000000000000000000000000000000000"] {
                invalid(doc, src, 0, reason)?;
            }
            invalid(doc, b"[0, -9007199254740992]", 4, reason)
        })
    }

    #[test]
    fn dates_and_times() -> Test {
        run(|doc| {
            let src = b"[1,  -1,-2,2023-02-29,2024-02-30,2024-04-31,2024-06-31,03:04,03:04:05,03:04:05.123,\
                2024-01-02T03:04:05Z,2024-01-02t03:04:05z,2024-01-02T03:04,2024-01-02T03:04:05,\
                2024-01-02 03:04:05,2024-01-02T03:04:05.123456789+07:30,2024-01-02T03:04-04:30] # end";
            let (v, end) = value_at(src, 0, doc).map_err(|_| "date forms")?;
            if src.get(end..) != Some(b" # end") || json(v, doc)? !=
                b"[1,-1,-2,{},{},{},{},{},{},{},{},{},{},{},{},{},{}]\n" { return Err("date consumption"); }
            invalid(doc, b"[2024-01-02T03:04-0430]", 1, b"invalid date")?;
            if !matches!(value_at(b"2024-01-02T03:04-0430 \n", 0, doc), Ok((Value::Object(_), 21))) {
                return Err("compact offset");
            }
            for bad in [b"2024-13-01".as_slice(), b"2024-01-32", b"2024-00-01", b"2024-01-00",
                b"24:00", b"23:60", b"23:59:60", b"03:04.5", b"03:04:05.", b"2024-01-02 24:00",
                b"2024-01-02T03:04:05+24:00", b"2024-01-02T03:04:05.1-00:60"] {
                invalid(doc, bad, 0, b"invalid date")?;
            }
            Ok(())
        })
    }

    #[test]
    fn numeric_diagnostics() -> Test {
        run(|doc| {
            invalid(doc, b"0o8", 2, b"illegal character in numeric literal")?;
            invalid(doc, b"0b2", 2, b"illegal character in numeric literal")?;
            invalid(doc, b"0_0", 0, b"illegal leading zero")?;
            invalid(doc, b"01.5", 0, b"illegal leading zero")?;
            invalid(doc, b"1__2", 2, b"illegal underscore")?;
            invalid(doc, b"0x", 2, b"unfinished numeric value")
        })
    }

    #[test]
    fn escapes_and_boundaries() -> Test {
        run(|doc| {
            invalid(doc, br#""\q""#, 2, b"unrecognised escape sequence")?;
            invalid(doc, br#""\uD800""#, 1, b"invalid unicode escape")?;
            invalid(doc, br#""\xG1""#, 3, b"invalid non-hex character in unicode escape")?;
            invalid(doc, b"[1 2]", 3, b"expected comma or end of structure")?;
            invalid(doc, b"[1 #x", 5, b"expected comma or end of structure")?;
            for (src, end) in [(b"truex".as_slice(), 4), (b"nanx", 3), (br#""""a"""""""#, 9)] {
                if !matches!(value_at(src, 0, doc), Ok((_, at)) if at == end) { return Err("suffix"); }
            }
            let (v, _) = value_at(br#""\e\x41""#, 0, doc).map_err(|_| "escapes")?;
            if json(v, doc)? != b"\"\\u001bA\"\n" { return Err("escape values"); }
            Ok(())
        })
    }

    #[test]
    fn malformed_inputs() -> Test {
        run(|doc| {
            for src in [b"".as_slice(), b"[,", b"[1,,2]", b"{a=1,a=2}", b"{a=1,a.b=2}",
                b"{a={},a.b=0}", b"{a=2,,}", b"{a.}", b"{a=\n1}", b"{a.\nb=1}", b"0_2", b"01", b"-0x2", b"0o8", b"0b_1",
                b"2023-02-32", b"0x", b"1__2", b"1_", b"1._0", b"1e_5", b"+.5", b"3.", b"4e+", b"[falsey]",
                b"'abc", b"'\0'", b"'\xff'", b"\"\\q\"", b"\"\\uD800\"", b"\"\\U00110000\""] {
                if !matches!(value_at(src, 0, doc), Err(QueryFail::Parse(_))) {
                    return Err("invalid token accepted");
                }
            }
            let mut scan = Scanner::new(2, 0, doc.values.budget());
            if !matches!(scan.poll(b"x=[0, bad]", doc, || false), Ok(Scan::Invalid(6, INVALID))) {
                return Err("nested byte offset");
            }
            Ok(())
        })
    }

    #[test]
    fn pause_resume_and_cancel() -> Test {
        run(|doc| {
            let src = b"[# a long comment crossing the poll boundary\n\
                \"abcdefghijklmnopqrstuvwxyz\",1.00000000000000000000000,\
                2024-01-02 03:04:05.123456789012345678901234567890-01:00]";
            let mut scan = Scanner::new(0, 0, doc.values.budget());
            if !matches!(scan.poll(src, doc, || true), Ok(Scan::Yield)) || scan.pos != 0 {
                return Err("no fuel");
            }
            let mut spent = false;
            if !matches!(scan.poll(src, doc, || core::mem::replace(&mut spent, true)), Ok(Scan::Yield))
                || scan.pos == 0 || scan.pos >= src.len() { return Err("first poll"); }
            let pos = scan.pos;
            if !matches!(scan.poll(src, doc, || true), Ok(Scan::Yield)) || scan.pos != pos {
                return Err("interrupted scan advanced");
            }
            for tick in 0..32 {
                let mut spent = false;
                match scan.poll(src, doc, || core::mem::replace(&mut spent, true)) {
                    Ok(Scan::Yield) => {}
                    Ok(Scan::Ready(v, end)) if end == src.len() && tick > 2
                        && json(v, doc)? == b"[\"abcdefghijklmnopqrstuvwxyz\",1,{}]\n" => return Ok(()),
                    _ => return Err("resume"),
                }
            }
            Err("stalled")
        })
    }

    #[test]
    fn charged_limits() -> Test {
        use crate::fiber::Fail;
        run(|doc| {
            let caps = Caps::of_limits(&Resolved::of_profile(0));
            for (src, exact, low, name) in [
                (b"[[[]]]".as_slice(), Caps { depth: 3, ..caps }, Caps { depth: 2, ..caps }, "maxQueryDepth"),
                (b"{a.b=1}", Caps { elements: 2, ..caps }, Caps { elements: 1, ..caps }, "maxQueryElements"),
                (b"[1,2]", Caps { array: 2, ..caps }, Caps { array: 1, ..caps }, "maxArrayElements"),
                (b"\"\\U0001f603\"", Caps { string: 2, ..caps }, Caps { string: 1, ..caps }, "maxStringLength"),
                (b"1_23", Caps { string: 3, ..caps }, Caps { string: 2, ..caps }, "maxStringLength"),
                (b"true", Caps { work: 1, ..caps }, Caps { work: 0, ..caps }, "maxWorkUnits"),
            ] {
                *doc.meter = Meter::new(exact, doc.values.budget());
                value_at(src, 0, doc).map_err(|_| "at cap")?;
                *doc.meter = Meter::new(low, doc.values.budget());
                if !matches!(value_at(src, 0, doc),
                    Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) if limit == name) {
                    return Err("wrong limit");
                }
            }
            *doc.meter = Meter::new(Caps { depth: 8, ..caps }, doc.values.budget());
            match value_at(&[b'['; 8192], 0, doc) {
                Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryDepth", .. })) => Ok(()),
                _ => Err("deep array"),
            }
        })
    }
}
