//! One YAML scalar or flow collection. Block indentation belongs to the caller.
use super::y_format::Doc;
use crate::cmd::jq_core::{json, ArrayId, ObjectId, QueryFail, TextId, Value};
use crate::cmd::support;
use crate::fiber::BYTE_CHUNK;
use crate::mem::{Budget, KBytes, KMap, KVec, MemError};
use crate::num::{next_utf8_recovery, parse_f64_strict, PrintfFloatScan};

type Read<T> = Result<T, QueryFail>;

fn implicit(raw: &[u8]) -> Option<Value> {
    Some(match raw {
        b"" | b"~" | b"null" | b"Null" | b"NULL" => Value::Null,
        b"true" | b"True" | b"TRUE" => Value::Bool(true),
        b"false" | b"False" | b"FALSE" => Value::Bool(false),
        b".inf" | b".Inf" | b".INF" | b"+.inf" | b"+.Inf" | b"+.INF" => Value::Num(f64::INFINITY),
        b"-.inf" | b"-.Inf" | b"-.INF" => Value::Num(f64::NEG_INFINITY),
        b".nan" | b".NaN" | b".NAN" => Value::Num(f64::NAN),
        [b'0', b'X' | b'O' | b'b' | b'B', ..] => return None,
        [b'+' | b'-', b'I', ..] => return None,
        [b'0'..=b'9' | b'.' | b'-' | b'+', ..] => Value::Num(parse_f64_strict(raw)?),
        _ => return None,
    })
}

fn text(bytes: &[u8], units: u64, doc: &mut Doc<'_>) -> Read<Value> {
    intern(bytes, units, doc).map(Value::Text)
}

fn intern(bytes: &[u8], units: u64, doc: &mut Doc<'_>) -> Read<TextId> {
    doc.meter.string(units)?;
    doc.meter.charge(bytes.len() as u64 * 2)?;
    let len = u32::try_from(units).map_err(|_| MemError::Overflow)?;
    Ok(doc.values.try_text(bytes, len)?)
}

fn key_name(value: Value, doc: &mut Doc<'_>) -> Read<TextId> {
    let number;
    let bytes: &[u8] = match value {
        Value::Text(id) => return Ok(id),
        Value::Null => b"",
        Value::Bool(true) => b"true",
        Value::Bool(false) => b"false",
        Value::Num(n) => {
            number = crate::num::f64_to_js_text(n, doc.values.budget())?;
            number.as_str().as_bytes()
        }
        _ => return Err(MemError::Overflow.into()),
    };
    intern(bytes, bytes.len() as u64, doc)
}

fn hex(src: &[u8], n: usize) -> Option<u32> {
    src.get(..n)?.iter().try_fold(0u32, |v, &b| Some((v << 4) | char::from(b).to_digit(16)?))
}

// Input begins immediately after the backslash. Return code point and consumed bytes.
fn escape(src: &[u8]) -> Option<(u32, usize)> {
    let cp = match *src.first()? {
        b'0' => 0, b'a' => 7, b'b' => 8, b't' | b'\t' => 9,
        b'n' => 10, b'v' => 11, b'f' => 12, b'r' => 13, b'e' => 27,
        b'N' => 0x85, b'_' => 0xa0, b'L' => 0x2028, b'P' => 0x2029,
        b @ (b' ' | b'"' | b'/' | b'\\') => u32::from(b),
        b @ (b'x' | b'u' | b'U') => {
            let n = match b { b'x' => 2, b'u' => 4, _ => 8 };
            let cp = hex(src.get(1..)?, n)?;
            if (0xd800..0xdc00).contains(&cp) {
                let low = hex(src.get(5..)?.strip_prefix(b"\\u")?, 4)?;
                if !(0xdc00..0xe000).contains(&low) { return None; }
                return Some((0x10000 + ((cp - 0xd800) << 10) + low - 0xdc00, 11));
            }
            return char::from_u32(cp).map(|_| (cp, n + 1));
        }
        _ => return None,
    };
    Some((cp, 1))
}

#[derive(Clone, Copy)]
enum Frame {
    List(ArrayId),
    Map(ObjectId, Option<TextId>),
    Pair(ObjectId, Option<TextId>),
}

#[derive(Clone, Copy)]
enum Phase {
    Start,
    Tag,
    Plain,
    Number,
    Recover(usize),
    Quote(u8),
    Colon,
    BadKey,
    // Delay sequence insertion until the next token rules out a pair.
    Comma(Value),
    Error(Problem),
}

#[derive(Default)]
enum Fold {
    #[default]
    Inline,
    Escaped,
    Single,
    Multiple,
}

fn line_break(src: &[u8]) -> usize {
    match src {
        [b'\n', ..] => 1,
        [b'\r', b'\n', ..] => 2,
        _ => 0,
    }
}

// Long numeric candidates need their own cursor. A decimal prefix only counts
// if it consumed the entire token, including an optional exponent sign.
#[derive(Default)]
struct Numeric {
    scan: PrintfFloatScan,
    consumed: usize,
    radix_value: f64,
}

impl Numeric {
    fn step(&mut self, raw: &[u8]) -> Option<Option<Value>> {
        if let [b'0', base @ (b'x' | b'o'), ..] = raw {
            let radix = if *base == b'x' { 16 } else { 8 };
            self.consumed = self.consumed.max(2);
            for _ in 0..BYTE_CHUNK {
                let Some(&b) = raw.get(self.consumed) else { return Some(Some(Value::Num(self.radix_value))) };
                let Some(d) = char::from(b).to_digit(radix) else { return Some(None) };
                self.radix_value = self.radix_value * f64::from(radix) + f64::from(d);
                self.consumed += 1;
            }
            return None;
        }
        if self.consumed == 0 && matches!(raw.first(), Some(b'+' | b'-')) { self.consumed = 1; }
        for _ in 0..BYTE_CHUNK {
            if let Some(result) = self.scan.step(raw) {
                return Some(if self.consumed == raw.len() { result.map(Value::Num) } else { None });
            }
            let sign = matches!(raw.get(self.consumed..), Some([b'e' | b'E', b'+' | b'-', ..]));
            self.consumed += 1 + usize::from(sign);
        }
        None
    }
}

/// No borrowed input or document state survives a yield.
pub(crate) struct Flow {
    stack: KVec<Frame>,
    // Only resolved non-text keys need extra state. The bit records a
    // distinct text key with the same JSON name, in either insertion order.
    typed: KMap<(ObjectId, TextId), bool>,
    depth: u64,
    phase: Phase,
    at: usize,
    start: usize,
    end: usize,
    units: u64,
    force_text: bool,
    comment: bool,
    number: Numeric,
    // First byte needing recovery while scanning, then the location of a multiline key error.
    special: Option<usize>,
    blanks: usize,
    fold: Fold,
    decoded: KBytes,
}

impl Flow {
    /// Start at a byte cursor, accounting for surrounding block containers.
    pub(crate) fn new(at: usize, depth: u64, budget: &Budget) -> Self {
        Self {
            stack: KVec::new_in(budget), depth, phase: Phase::Start, at,
            start: at, end: at, units: 0, force_text: false, comment: false, decoded: KBytes::new_in(budget),
            number: Numeric::default(), special: None, blanks: 0, fold: Fold::Inline,
            typed: KMap::new_in(budget),
        }
    }

    fn key(&self) -> bool {
        matches!(self.stack.last(), Some(Frame::Map(_, None) | Frame::Pair(_, None)))
    }
}

#[derive(Clone, Copy)]
enum Mark {
    Point,
    Comment,
    Span(usize),
}

// Bound diagnostic lookahead after the second colon. Ignore separators in quoted or nested values.
fn bad_pair(src: &[u8], start: usize, colon: usize) -> Problem {
    let mut problem = Problem::new(b"Block collections are not allowed within flow collections", start);
    let mut key = None;
    let mut line = start;
    let mut comment = false;
    let mut depth = 0;
    let mut quote = None;
    let mut escaped = false;
    for (i, &b) in src.iter().enumerate().skip(colon + 1).take(80) {
        if b == b'\n' { line = i + 1; comment = false; }
        if comment { continue; }
        if let Some(q) = quote {
            if !escaped && b == q { quote = None; }
            escaped = !escaped && q == b'"' && b == b'\\';
        } else {
            if b.is_ascii_whitespace() { continue; }
            if b == b'#' && src.get(i - 1).is_some_and(u8::is_ascii_whitespace) {
                if key.is_some() || line == start { break; }
                comment = true;
                continue;
            }
            let first = *key.get_or_insert(i);
            let initial = src.get(first);
            match b {
                b',' | b'}' | b']' if depth == 0 => {
                    if first != i && first == line {
                        problem = Problem::new(b"Implicit map keys need to be followed by map values", first);
                    }
                    let end = if first == i && line != start { colon + 1 } else { i };
                    problem.mark = Mark::Span(end.saturating_sub(problem.at));
                    break;
                }
                b':' | b'?' if depth == 0 && (b == b':' || first == i) && !matches!(initial, Some(b'[' | b'{')) => {
                    if line != start && (first >= line || i == line) { break; }
                    if matches!(initial, Some(b'\'' | b'"')) || separated(src.get(i + 1..).unwrap_or_default(), true) {
                        return Problem::new(b"Nested mappings are not allowed in compact mappings", first);
                    }
                }
                b'[' | b'{' => depth += 1,
                b']' | b'}' => depth -= 1,
                b'\'' | b'"' => quote = Some(b),
                _ => {}
            }
        }
    }
    problem
}

/// Lazily locate the line only on error. Y3 may use the same cursor for block errors.
#[derive(Clone, Copy)]
pub(crate) struct Problem {
    mark: Mark,
    message: &'static [u8],
    at: usize,
    scan: usize,
    line: u64,
    column: u64,
    previous: usize,
    start: usize,
}

impl Problem {
    pub(crate) fn new(message: &'static [u8], at: usize) -> Self {
        Self { message, mark: Mark::Point, at, scan: 0, line: 1, column: 1, previous: 0, start: 0 }
    }

    /// Advance one chunk. The caller adds the command prefix and final newline.
    pub(crate) fn step(&mut self, src: &[u8], doc: &mut Doc<'_>) -> Read<()> {
        doc.meter.charge(1)?;
        let stop = self.at.min(src.len());
        let limit = stop.min(self.scan.saturating_add(BYTE_CHUNK));
        while self.scan < limit {
            let Some(rest) = src.get(self.scan..stop) else { break };
            let (cp, n) = next_utf8_recovery(rest);
            self.scan += n;
            if cp == 10 {
                self.line += 1;
                self.column = 1;
                self.previous = self.start;
                self.start = self.scan;
            } else {
                self.column += 1 + u64::from(cp > 0xffff);
            }
        }
        if self.scan < stop { return Ok(()); }

        doc.meter.charge(3 * BYTE_CHUNK as u64)?;
        let tail = src.get(stop..).unwrap_or_default();
        let after = tail.iter().take(80).take_while(|&&b| !matches!(b, b'\n' | b'\r')).count();
        let indent_only = stop.saturating_sub(self.start) <= 80 &&
            src.get(self.start..stop).is_some_and(|s| s.iter().all(u8::is_ascii_whitespace));
        let from = if indent_only { self.previous } else { self.start };
        let begin = from.max(stop.saturating_sub(80));
        let excerpt = src.get(begin..stop + after).unwrap_or_default();
        let indent = support::utf8::utf16_len(src.get(self.start.max(begin)..stop).unwrap_or_default());
        let line = tail.get(..after).unwrap_or_default();
        let span = match self.mark {
            Mark::Point => 0,
            Mark::Comment => after,
            Mark::Span(n) => n,
        };
        let width = support::utf8::utf16_len(line.get(..span).unwrap_or_default()).max(1);
        let carets = [b'^'; 80];
        let underline = carets.get(..width as usize).unwrap_or(b"^");
        let spaces = [b' '; 80];
        let padding = spaces.get(..indent as usize).unwrap_or_default();
        let mut a = [0; 20];
        let mut b = [0; 20];
        let parts = [self.message, b" at line ", support::fmt_u64(self.line, &mut a),
            b", column ", support::fmt_u64(self.column, &mut b), b":\n\n", excerpt, b"\n", padding, underline, b"\n"];
        doc.meter.string(parts.iter().map(|part| part.len() as u64).sum())?;
        Err(json::build(doc.values.budget(), |out| {
            for part in parts { out.bytes(part)?; }
            Ok(())
        }))
    }
}

impl Flow {
    fn error(&mut self, message: &'static [u8], at: usize) {
        self.phase = Phase::Error(Problem::new(message, at));
    }

    fn accept(&mut self, value: Value, doc: &mut Doc<'_>) -> Read<Option<Value>> {
        self.force_text = false;
        self.phase = Phase::Comma(value);
        let single = matches!(self.stack.last(), Some(Frame::Pair(..)));
        match self.stack.last_mut() {
            None => return Ok(Some(value)),
            Some(Frame::List(_)) => {}
            Some(Frame::Map(id, key) | Frame::Pair(id, key)) => {
                if let Some(name) = key.take() {
                    doc.values.try_set(*id, name, value)?;
                } else {
                    let name = key_name(value, doc)?;
                    let pair = (*id, name);
                    let present = doc.values.object_get(*id, name).is_some();
                    let duplicate = match (self.typed.get_mut(&pair), value) {
                        (Some(seen), Value::Text(_)) => core::mem::replace(seen, true),
                        (None, Value::Text(_)) => present,
                        (Some(_), Value::Num(n)) => !n.is_nan(),
                        (Some(_), _) => true,
                        (None, _) => false,
                    };
                    if duplicate {
                        self.error(b"Map keys must be unique", self.start);
                    } else {
                        doc.meter.member(false, doc.values.object_len(*id))?;
                        if !single && !matches!(value, Value::Text(_)) && !self.typed.contains_key(&pair) {
                            self.typed.try_insert(pair, present)?;
                        }
                        *key = Some(name);
                        self.phase = Phase::Colon;
                    }
                }
            }
        }
        Ok(None)
    }
}

fn separated(src: &[u8], flow: bool) -> bool {
    src.first().is_none_or(|b| b.is_ascii_whitespace() || (flow && b",[]{}".contains(b)))
}

impl Flow {
    fn tag(&mut self, src: &[u8]) {
        for _ in 0..BYTE_CHUNK {
            let rest = src.get(self.at..).unwrap_or_default();
            if separated(rest, true) {
                self.force_text = src.get(self.start..self.at) == Some(b"!!str");
                self.phase = Phase::Start;
                break;
            }
            self.at += 1;
        }
    }

    fn plain(&mut self, src: &[u8], doc: &mut Doc<'_>) -> Read<Option<Value>> {
        let flow = !self.stack.is_empty();
        let limit = self.at.saturating_add(BYTE_CHUNK);
        while self.at < limit {
            let Some(rest) = src.get(self.at..) else { break };
            let Some(&b) = rest.first() else { break };
            let br = line_break(rest);
            if (!flow && matches!(b, b'\r' | b'\n'))
                || (flow && b",]}".contains(&b))
                || (b == b':' && separated(rest.get(1..).unwrap_or_default(), flow))
                || (b == b'#' && self.at > self.end)
            {
                break;
            }
            if br != 0 {
                self.special.get_or_insert(self.at);
                self.at += br;
                self.units += br as u64;
                continue;
            }
            let (cp, len) = next_utf8_recovery(rest);
            if len == 1 && b >= 128 { self.special.get_or_insert(self.at); }
            self.at += len;
            self.units += 1 + u64::from(cp > 0xffff);
            if !matches!(b, b' ' | b'\t') { self.end = self.at; }
        }
        if self.at >= limit { return Ok(None); }
        let raw = src.get(self.start..self.end).unwrap_or_default();
        self.units = self.units.saturating_sub(self.at.saturating_sub(self.end) as u64);
        if self.special.is_some_and(|pos| pos < self.end) {
            self.special = None;
            self.phase = Phase::Recover(self.at);
            self.at = self.start;
            self.units = 0;
            self.decoded.clear();
            return Ok(None);
        }
        let implicit = if self.force_text {
            None
        } else if raw.len() > BYTE_CHUNK && matches!(raw.first(), Some(b'0'..=b'9' | b'.' | b'-' | b'+')) {
            self.number = Numeric::default();
            self.phase = Phase::Number;
            return Ok(None);
        } else {
            doc.meter.charge(raw.len() as u64)?;
            implicit(raw)
        };
        let value = match implicit {
            Some(v) => v,
            None => text(raw, self.units, doc)?,
        };
        self.accept(value, doc)
    }

    fn number(&mut self, src: &[u8], doc: &mut Doc<'_>) -> Read<Option<Value>> {
        let raw = src.get(self.start..self.end).unwrap_or_default();
        let value = match self.number.step(raw) {
            None => return Ok(None),
            Some(Some(value)) => value,
            Some(None) => text(raw, self.units, doc)?,
        };
        self.accept(value, doc)
    }

    fn push(&mut self, cp: u32, doc: &Doc<'_>) -> Read<()> {
        self.units += 1 + u64::from(cp > 0xffff);
        doc.meter.string(self.units)?;
        Ok(support::push_cp_utf8(&mut self.decoded, cp)?)
    }

    // Delay horizontal whitespace until the next byte decides whether to
    // keep it. Drain the original bytes with the same poll bound as input.
    fn decode(&mut self, src: &[u8], quote: Option<u8>, doc: &mut Doc<'_>) -> Read<Option<Value>> {
        let limit = self.at.saturating_add(BYTE_CHUNK);
        for _ in 0..BYTE_CHUNK {
            if self.at >= limit { break; }
            let rest = src.get(self.at..).unwrap_or_default();
            if matches!(rest.first(), Some(b' ' | b'\t')) {
                if matches!(self.fold, Fold::Inline) { self.blanks += 1; }
                self.at += 1;
                continue;
            }
            let br = line_break(rest);
            if br != 0 {
                self.special = Some(self.start);
                self.blanks = 0;
                self.at += br;
                self.fold = match self.fold {
                    Fold::Single | Fold::Multiple => {
                        self.push(10, doc)?;
                        Fold::Multiple
                    }
                    _ => Fold::Single,
                };
                continue;
            }
            if self.blanks > 0 {
                let b = src.get(self.at - self.blanks).ok_or(MemError::Overflow)?;
                self.push(u32::from(*b), doc)?;
                self.blanks -= 1;
                continue;
            }
            if matches!(self.fold, Fold::Single) { self.push(32, doc)?; }
            self.fold = Fold::Inline;
            let Some(&b) = rest.first() else {
                if let Phase::Recover(next) = self.phase {
                    self.at = next;
                    let value = text(&self.decoded, self.units, doc)?;
                    return self.accept(value, doc);
                }
                self.error(b"Missing closing quote", self.at);
                break;
            };
            let (cp, len) = if Some(b) == quote {
                if b == b'\'' && rest.get(1) == Some(&b) {
                    (u32::from(b), 2)
                } else {
                    self.at += 1;
                    let value = text(&self.decoded, self.units, doc)?;
                    return self.accept(value, doc);
                }
            } else if quote == Some(b'"') && b == b'\\' {
                let tail = rest.get(1..).unwrap_or_default();
                let br = line_break(tail);
                if br != 0 {
                    self.special = Some(self.start);
                    self.at += br + 1;
                    self.fold = Fold::Escaped;
                    continue;
                }
                let Some((cp, n)) = escape(tail) else {
                    self.error(b"Invalid escape sequence", self.at);
                    break;
                };
                (cp, n + 1)
            } else {
                next_utf8_recovery(rest)
            };
            self.push(cp, doc)?;
            self.at += len;
        }
        Ok(None)
    }
}

impl Flow {
    // Skip separation whitespace and comments without consuming the next block line.
    fn skip(&mut self, src: &[u8]) -> bool {
        for _ in 0..BYTE_CHUNK {
            let Some(&b) = src.get(self.at) else { return false };
            if matches!(b, b'\n' | b'\r') {
                if self.stack.is_empty() { return false; }
                self.special.get_or_insert(self.at);
                self.comment = false;
            } else if b == b'#' {
                if !self.comment && self.at > 0
                    && !src.get(self.at - 1).is_some_and(u8::is_ascii_whitespace) {
                    let msg = b"Comments must be separated from other tokens by white space characters";
                    self.phase = Phase::Error(Problem { mark: Mark::Comment, ..Problem::new(msg, self.at) });
                    return true;
                }
                self.comment = true;
            } else if !self.comment && !matches!(b, b' ' | b'\t') {
                return false;
            }
            self.at += 1;
        }
        true
    }

    fn open(&mut self, b: u8, doc: &mut Doc<'_>) -> Read<()> {
        doc.meter.depth(self.depth.saturating_add(self.stack.len() as u64 + 1))?;
        self.stack.try_push(match b {
            b'[' => Frame::List(doc.values.try_array()?),
            b'{' => Frame::Map(doc.values.try_object()?, None),
            _ => Frame::Pair(doc.values.try_object()?, None),
        })?;
        self.force_text = false;
        Ok(())
    }

    fn token(&mut self, src: &[u8], doc: &mut Doc<'_>) -> Read<Option<Value>> {
        if self.skip(src) { return Ok(None); }
        let next = src.get(self.at).copied();
        if let Some(top) = self.stack.last().copied() {
            let list = matches!(top, Frame::List(_));
            let pair = matches!(top, Frame::Pair(..));
            let close = if list || pair { b']' } else { b'}' };
            let Some(b) = next.filter(|&b| !matches!(b, b']' | b'}') || b == close) else {
                let msg: &[u8] = if list || pair { b"Flow sequence must end with a ]" }
                    else { b"Flow map must end with a }" };
                self.error(msg, self.at);
                return Ok(None);
            };
            let delimiter = b == b',' || b == close;
            let missing: &[u8] = if pair { b"Missing , between flow sequence items" }
                else { b"Missing , between flow map items" };
            if matches!(self.phase, Phase::BadKey) {
                self.error(missing, self.at);
                return Ok(None);
            }
            if let Phase::Comma(value) = self.phase {
                let collection = matches!(value, Value::Array(_) | Value::Object(_));
                if b == b':' && !collection {
                    if list {
                        if !matches!(src.get(self.start), Some(b'\'' | b'"'))
                            && !separated(src.get(self.at + 1..).unwrap_or_default(), true) {
                            let span = src.iter().skip(self.at).take(80).take_while(|b| !b",[]{}\r\n".contains(b)).count();
                            let msg = b"Missing space after : in flow sequence";
                            self.phase = Phase::Error(Problem { mark: Mark::Span(span), ..Problem::new(msg, self.at) });
                        } else if let Some(pos) = self.special {
                            self.error(b"Implicit keys of flow sequence pairs need to be on a single line", pos);
                        } else {
                            self.open(b, doc)?;
                            return self.accept(value, doc);
                        }
                    } else if self.special == Some(self.start) {
                        self.error(b"Implicit keys need to be on a single line", self.start);
                    } else if self.special.is_some() {
                        self.error(missing, self.at);
                    } else {
                        self.phase = Phase::Error(bad_pair(src, self.start, self.at));
                    }
                    return Ok(None);
                }
                if !delimiter {
                    self.error(if collection && b == b'[' { b"Unexpected flow-seq-start at node end" }
                        else if collection && b == b'{' { b"Unexpected flow-map-start at node end" }
                        else if list { b"Missing , or : between flow sequence items" }
                        else { missing }, self.at);
                    return Ok(None);
                }
                if let Frame::Pair(id, _) = top {
                    self.stack.pop();
                    return self.accept(Value::Object(id), doc);
                }
                if let Frame::List(id) = top {
                    doc.meter.member(true, doc.values.array(id).len())?;
                    doc.values.try_push(id, value)?;
                }
                if b == b',' {
                    self.at += 1;
                    self.phase = Phase::Start;
                    return Ok(None);
                }
            } else if delimiter && (pair || matches!(top, Frame::Map(_, Some(_)))) {
                return self.accept(Value::Null, doc);
            } else if matches!(self.phase, Phase::Colon) {
                if b == b':' {
                    self.at += 1;
                    self.phase = Phase::Start;
                } else {
                    self.error(b"Missing : between flow map key and value", self.at);
                }
                return Ok(None);
            }
            if b == close {
                self.at += 1;
                self.stack.pop();
                return self.accept(match top {
                    Frame::List(id) => Value::Array(id),
                    Frame::Map(id, _) | Frame::Pair(id, _) => Value::Object(id),
                }, doc);
            }
            if b == b',' {
                self.error(if list { b"Unexpected , in flow sequence" } else { b"Unexpected , in flow map" }, self.at);
                return Ok(None);
            }
            if matches!(b, b'?' | b':') && !self.key() && separated(src.get(self.at + 1..).unwrap_or_default(), true) {
                if b == b'?' {
                    if list { self.open(b, doc)?; } else { self.phase = Phase::BadKey; }
                    self.at += 1;
                    return Ok(None);
                }
                if !list {
                    self.error(if pair { b"Unexpected : in flow sequence" } else { b"Unexpected : in flow map" }, self.at);
                    return Ok(None);
                }
            }
        }
        self.start = self.at;
        self.units = 0;
        self.special = None;
        match next {
            Some(b'[' | b'{') if self.key() => self.error(b"Expected a scalar key", self.at),
            Some(b @ (b'[' | b'{')) => {
                self.open(b, doc)?;
                self.at += 1;
            }
            Some(b @ (b'\'' | b'"')) => {
                self.decoded.clear();
                self.phase = Phase::Quote(b);
                self.at += 1;
            }
            Some(b'!') => self.phase = Phase::Tag,
            _ => {
                self.phase = Phase::Plain;
                self.end = self.at;
            }
        }
        Ok(None)
    }

    /// Poll with the same document bytes and arena until a value and the next byte
    /// offset are ready. None suspends the cursor without committing another member.
    pub(crate) fn poll(&mut self, src: &[u8], doc: &mut Doc<'_>,
        mut should_yield: impl FnMut() -> bool) -> Read<Option<(Value, usize)>> {
        while !should_yield() {
            doc.meter.charge(1)?;
            let value = match self.phase {
                Phase::Error(ref mut problem) => { problem.step(src, doc)?; None }
                Phase::Tag => { self.tag(src); None }
                Phase::Plain => self.plain(src, doc)?,
                Phase::Number => self.number(src, doc)?,
                Phase::Recover(_) => self.decode(src.get(..self.end).ok_or(MemError::Overflow)?, None, doc)?,
                Phase::Quote(q) => self.decode(src, Some(q), doc)?,
                _ => self.token(src, doc)?,
            };
            if let Some(value) = value { return Ok(Some((value, self.at))); }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::y_format::{Csv, Scan, Scanner};
    use crate::cmd::jq_core::{Caps, JsonMode, Meter, Next, Reader, Style, Values, Writer};
    use crate::limits::Resolved;
    use crate::mem::{KChunks, LimitId};

    type Test<T = ()> = Result<T, &'static str>;

    fn with_doc(run: impl FnOnce(&mut Doc<'_>) -> Test) -> Test {
        crate::mem::testing::reset(1 << 30);
        let b = Budget::root(LimitId(42), 1 << 40).map_err(|_| "budget")?;
        let limits = Resolved::of_profile(0);
        let mut values = Values::new_in(&b);
        let mut csv = Csv::new(&limits);
        let mut meter = Meter::new(Caps::of_limits(&limits), &b);
        let Ok(Scan::Ready(options)) = Scanner::default().poll(&[], &mut meter, || false)
            else { return Err("default options") };
        run(&mut Doc { options: &options, values: &mut values, meter: &mut meter, csv: &mut csv })
    }

    fn one(input: &[u8], at: usize, depth: u64, doc: &mut Doc<'_>) -> Read<(Value, usize)> {
        let mut flow = Flow::new(at, depth, doc.values.budget());
        for _ in 0..input.len().saturating_mul(5) + 10 {
            let mut spent = false;
            if let Some(pair) = flow.poll(input, doc, || core::mem::replace(&mut spent, true))? {
                return Ok(pair);
            }
        }
        Err(MemError::Overflow.into())
    }

    // The two composite probes have one scalar per field. Supply only the block
    // boundaries here until Y3 takes over indentation and Y7 replays the scripts.
    fn decode(input: &[u8], doc: &mut Doc<'_>) -> Read<Value> {
        let (root, end) = one(input, 0, 0, doc)?;
        if input.get(end) != Some(&b':') { return Ok(root); }
        let id = doc.values.try_object()?;
        for line in input.split(|&b| b == b'\n') {
            let (Value::Text(key), colon) = one(line, 0, 1, doc)? else { return Err(MemError::Overflow.into()) };
            if line.get(colon) != Some(&b':') { return Err(MemError::Overflow.into()); }
            let (v, _) = one(line, colon + 1, 1, doc)?;
            doc.meter.member(false, doc.values.object_len(id))?;
            doc.values.try_set(id, key, v)?;
        }
        Ok(Value::Object(id))
    }

    fn field(obj: Value, name: &[u8], doc: &mut Doc<'_>) -> Test<Value> {
        let Value::Object(id) = obj else { return Err("expected fixture object") };
        let key = doc.values.try_text(name, name.len() as u32).map_err(|_| "key")?;
        doc.values.object_get(id, key).ok_or("missing field")
    }

    fn bytes(obj: Value, name: &[u8], doc: &mut Doc<'_>) -> Test<Vec<u8>> {
        let Value::Text(id) = field(obj, name, doc)? else { return Err("expected fixture text") };
        Ok(doc.values.text(id).to_vec())
    }

    fn steps(src: &[u8], doc: &mut Doc<'_>) -> Test<Vec<Value>> {
        let mut reader = Reader::new(src, JsonMode::Single, doc.values.budget()).map_err(|_| "fixture reader")?;
        let Ok(Next::Item(root)) = reader.next(doc.values, doc.meter) else { return Err("fixture") };
        let Value::Array(id) = field(root, b"steps", doc)? else { return Err("expected steps") };
        Ok(doc.values.array(id).to_vec())
    }

    fn render(value: Value, doc: &mut Doc<'_>) -> Test<Vec<u8>> {
        let mut out = KChunks::new_in(doc.values.budget());
        let mut writer = Writer::new(Style { compact: true, ..Style::default() }, doc.values.budget());
        loop {
            match writer.poll(value, doc.values, doc.meter, &mut out) {
                Ok(Next::Item(())) => continue,
                Ok(Next::End) => return Ok(out.chunks().flatten().copied().collect()),
                Err(_) => return Err("compact JSON"),
            }
        }
    }

    fn replay(case: &[u8], snapshot: &[u8]) -> Test {
        with_doc(|doc| {
            let inputs = steps(case, doc)?;
            let expected = steps(snapshot, doc)?;
            if inputs.len() != expected.len() { return Err("step count"); }
            for (input, snap) in inputs.into_iter().zip(expected) {
                let src = bytes(input, b"stdin", doc)?;
                let (status, stdout, stderr) = match decode(&src, doc) {
                    Ok(v) => (0., render(v, doc)?, vec![]),
                    Err(QueryFail::Parse(msg)) => (5., vec![],
                        [b"yq: parse error: ".as_slice(), msg.as_slice(), b"\n"].concat()),
                    Err(_) => return Err("terminal error in fixture"),
                };
                if field(snap, b"exitCode", doc)? != Value::Num(status) { return Err("status"); }
                if bytes(snap, b"stdout", doc)? != stdout { return Err("stdout"); }
                if bytes(snap, b"stderr", doc)? != stderr { return Err("stderr"); }
            }
            Ok(())
        })
    }

    macro_rules! y2_case {
        ($test:ident, $name:literal) => {
            #[test]
            fn $test() -> Test {
                replay(include_bytes!(concat!("../../../../test/cases/l15b1-s2/", $name, ".case.json")),
                    include_bytes!(concat!("../../../../test/cases/l15b1-s2/", $name, ".snap.json")))
            }
        };
    }

    y2_case!(recorded_scalars, "03-scalars");
    y2_case!(recorded_flow, "04-flow");
    y2_case!(recorded_review_keys, "review-keys");
    y2_case!(recorded_review_lines, "review-lines");
    y2_case!(recorded_review_messages, "review-messages");
    y2_case!(recorded_review_pairs, "review-pairs");

    #[test]
    fn delimiters_tags_and_cursor() -> Test {
        with_doc(|doc| {
            let src = br#"prefix {url: https://a:b, # ignore ]
  k: [!!str 012, 'it''s', "\x41\u03bb\U0001f600", "\uD83D\uDE00", a#b,],} tail"#;
            let (v, next) = one(src, 7, 2, doc).map_err(|_| "nested map")?;
            let want = r#"{"url":"https://a:b","k":["012","it's","Aλ😀","😀","a#b"]}"#;
            if render(v, doc)? != [want.as_bytes(), b"\n"].concat() || src.get(next..) != Some(b" tail") {
                return Err("quoted scalars or stop position");
            }
            let (v, _) = one(b"[{}, [], !other one, null, FALSE, true, 0o17, -2.5e+1]", 0, 0, doc)
                .map_err(|_| "types")?;
            if render(v, doc)? != b"[{},[],\"one\",null,false,true,15,-25]\n" { return Err("resolution"); }
            let (v, _) = one(b"\"\\0\\n\xff\"", 0, 0, doc).map_err(|_| "binary")?;
            if render(v, doc)? != "\"\\u0000\\nÿ\"\n".as_bytes() { return Err("recovery"); }
            for bad in [b"{z: 1, 'z': 2}".as_slice(), b"{x: [1,", b"{x: 2", b"[}", b"'a", br#""\u1""#,
                b"['a'#no space\n]"] {
                if !matches!(one(bad, 0, 0, doc), Err(QueryFail::Parse(_))) { return Err("invalid YAML"); }
            }
            Ok(())
        })
    }

    #[test]
    fn diagnostic_resumes_and_counts_utf16_columns() -> Test {
        with_doc(|doc| {
            let mut input = vec![b' '; BYTE_CHUNK * 3];
            input.extend_from_slice("\n{😀: 0, 😀: 1}".as_bytes());
            let Err(QueryFail::Parse(detail)) = one(&input, BYTE_CHUNK * 3 + 1, 0, doc)
                else { return Err("expected duplicate key"); };
            let want = "Map keys must be unique at line 2, column 9:\n\n{😀: 0, 😀: 1}\n        ^\n";
            if detail.as_slice() != want.as_bytes() { return Err("line or column"); }
            Ok(())
        })
    }

    #[test]
    fn exact_caps_and_one_over() -> Test {
        use crate::fiber::Fail;
        with_doc(|doc| {
            let base = Caps::of_limits(&Resolved::of_profile(0));
            for (caps, at, over, name) in [
                (Caps { depth: 3, ..base }, b"[{}]".as_slice(), b"[[{}]]".as_slice(), "maxQueryDepth"),
                (Caps { depth: 3, ..base }, b"[k: 0]", b"[k: []]", "maxQueryDepth"),
                (Caps { elements: 2, ..base }, b"[k: 0]", b"[k: 0,1]", "maxQueryElements"),
                (Caps { array: 1, ..base }, b"[k: 0]", b"[k: 0,k: 1]", "maxArrayElements"),
                (Caps { elements: 2, ..base }, b"{k: [0]}", b"{k: [0,1]}", "maxQueryElements"),
                (Caps { array: 2, ..base }, b"[0,1]", b"[0,1,2]", "maxArrayElements"),
                (Caps { string: 2, ..base }, br#""\U0001F600""#, br#""a\U0001F600""#, "maxStringLength"),
                (Caps { string: 3, ..base }, b"abc  # x", b"abcd", "maxStringLength"),
                (Caps { string: 3, ..base }, b"[a  \n  b]", b"['a\n  bc']", "maxStringLength"),
                (Caps { work: 2, ..base }, b"[]", b"[0]", "maxWorkUnits"),
            ] {
                *doc.meter = Meter::new(caps, doc.values.budget());
                one(at, 0, 1, doc).map_err(|_| "rejected exact cap")?;
                *doc.meter = Meter::new(caps, doc.values.budget());
                let result = one(over, 0, 1, doc);
                if !matches!(result, Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) if limit == name) {
                    return Err(name);
                }
            }
            Ok(())
        })
    }

    #[test]
    fn cancellation_and_deep_input() -> Test {
        with_doc(|doc| {
            let mut src = vec![b'['; 600];
            src.extend(vec![b']'; 600]);
            let mut flow = Flow::new(0, 0, doc.values.budget());
            if !matches!(flow.poll(&src, doc, || true), Ok(None)) || flow.at != 0 { return Err("zero fuel"); }
            let mut ticks = 12;
            let paused = flow.poll(&src, doc, || { ticks -= 1; ticks == 0 });
            if !matches!(paused, Ok(None)) || flow.stack.len() != 11 { return Err("pause"); }
            drop(flow);
            // The micro profile stops at 256 levels. Normal permits 1,000.
            if !matches!(one(&src, 0, 0, doc), Err(QueryFail::Fail(crate::fiber::Fail::CmdLimit {
                limit: "maxQueryDepth", ..
            }))) { return Err("micro depth"); }
            *doc.meter = Meter::new(Caps::of_limits(&Resolved::of_profile(3)), doc.values.budget());
            let (_, end) = one(&src, 0, 0, doc).map_err(|_| "deep flow")?;
            if end != src.len() { return Err("closing brackets"); }
            let gap = vec![b' '; BYTE_CHUNK * 2];
            let folded = [b"[a".as_slice(), &gap, b"\r\n", &gap, b"b,\"x\\\n", &gap,
                b"y\",'c", &gap, b"d'] tail"].concat();
            let (v, end) = one(&folded, 0, 0, doc).map_err(|_| "folding")?;
            let want = [b"[\"a b\",\"xy\",\"c".as_slice(), &gap, b"d\"]\n"].concat();
            if render(v, doc)? != want || folded.get(end..) != Some(b" tail") {
                return Err("resuming whitespace");
            }
            let pair = [b"['k'".as_slice(), &gap, b": [x: 2]] tail"].concat();
            let (v, end) = one(&pair, 0, 0, doc).map_err(|_| "split pair")?;
            if render(v, doc)? != b"[{\"k\":[{\"x\":2}]}]\n" || pair.get(end..) != Some(b" tail") {
                return Err("resuming pair");
            }
            let mut long = vec![b'#'];
            long.extend(vec![b'z'; BYTE_CHUNK * 8]);
            let mut input = [b"[ ".as_slice(), &long, b"\n'"].concat();
            input.extend(vec![b'a'; BYTE_CHUNK * 4]);
            input.extend_from_slice(b"']");
            let (Value::Array(id), end) = one(&input, 0, 0, doc).map_err(|_| "long scalar")?
                else { return Err("array") };
            if !matches!(doc.values.array(id), [Value::Text(id)] if doc.values.units(*id) == BYTE_CHUNK * 4)
                || end != input.len() { return Err("resumption"); }
            Ok(())
        })
    }

    #[test]
    fn long_candidates_yield_without_losing_suffixes() -> Test {
        with_doc(|doc| {
            let zeros = vec![b'0'; BYTE_CHUNK * 8];
            for (head, tail, want) in [
                (b"-".as_slice(), b"1.25e+2".as_slice(), -125.),
                (b"0x", b"ff", 255.), (b"0o", b"10", 8.),
            ] {
                let src = [head, &zeros, tail].concat();
                let mut flow = Flow::new(0, 0, doc.values.budget());
                let mut polls = 0;
                loop {
                    polls += 1;
                    if polls > 30 { return Err("no progress"); }
                    let mut spent = false;
                    let result = flow.poll(&src, doc, || core::mem::replace(&mut spent, true));
                    match result {
                        Ok(None) => continue,
                        Ok(Some((v, end))) if v == Value::Num(want) && end == src.len() && polls > 16 => break,
                        _ => return Err("numeric scan"),
                    }
                }
            }
            for suffix in [b"e+2x".as_slice(), b"\xff"] {
                let src = [&zeros[..], suffix].concat();
                let (Value::Text(id), _) = one(&src, 0, 0, doc).map_err(|_| "long text")?
                    else { return Err("numeric prefix") };
                let tail = if suffix == b"\xff" { "ÿ".as_bytes() } else { suffix };
                if doc.values.text(id) != [zeros.as_slice(), tail].concat() { return Err("suffix"); }
            }
            Ok(())
        })
    }
}
