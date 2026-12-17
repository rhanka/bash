//! One YAML scalar or flow collection. Block indentation belongs to the caller.
use super::y_format::Doc;
use crate::cmd::jq_core::{json, ArrayId, ObjectId, QueryFail, TextId, Value};
use crate::cmd::support;
use crate::fiber::BYTE_CHUNK;
use crate::mem::{Budget, KBytes, KVec, MemError};
use crate::num::{next_utf8_recovery, parse_f64_strict};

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
    doc.meter.string(units)?;
    doc.meter.charge(bytes.len() as u64 * 2)?;
    let len = u32::try_from(units).map_err(|_| MemError::Overflow)?;
    Ok(Value::Text(doc.values.try_text(bytes, len)?))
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
}

#[derive(Clone, Copy)]
enum Phase {
    Start,
    Tag,
    Plain,
    Quote(u8),
    Colon,
    Comma,
    Error(Problem),
}

/// No borrowed input or document state survives a yield.
pub(crate) struct Flow {
    stack: KVec<Frame>,
    depth: u64,
    phase: Phase,
    at: usize,
    start: usize,
    end: usize,
    units: u64,
    force_text: bool,
    comment: bool,
    decoded: KBytes,
}

impl Flow {
    /// Start at a byte cursor, accounting for surrounding block containers.
    pub(crate) fn new(at: usize, depth: u64, budget: &Budget) -> Self {
        Self {
            stack: KVec::new_in(budget), depth, phase: Phase::Start, at,
            start: at, end: at, units: 0, force_text: false, comment: false, decoded: KBytes::new_in(budget),
        }
    }

    fn key(&self) -> bool {
        matches!(self.stack.last(), Some(Frame::Map(_, None)))
    }
}

/// Lazily locate the line only on error. Y3 may use the same cursor for block errors.
#[derive(Clone, Copy)]
pub(crate) struct Problem {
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
        Self { message, at, scan: 0, line: 1, column: 1, previous: 0, start: 0 }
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
        let after = tail.iter().take(80).take_while(|&&b| b != b'\n').count();
        let from = if self.column == 1 { self.previous } else { self.start };
        let begin = from.max(stop.saturating_sub(80));
        let excerpt = src.get(begin..stop + after).unwrap_or_default();
        let indent = support::utf8::utf16_len(src.get(self.start.max(begin)..stop).unwrap_or_default());
        let spaces = [b' '; 80];
        let padding = spaces.get(..indent as usize).unwrap_or_default();
        let mut a = [0; 20];
        let mut b = [0; 20];
        let parts = [self.message, b" at line ", support::fmt_u64(self.line, &mut a),
            b", column ", support::fmt_u64(self.column, &mut b), b":\n\n", excerpt, b"\n", padding, b"^\n"];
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
        self.phase = Phase::Comma;
        match self.stack.last_mut() {
            None => return Ok(Some(value)),
            Some(Frame::List(id)) => {
                doc.meter.member(true, doc.values.array(*id).len())?;
                doc.values.try_push(*id, value)?;
            }
            Some(Frame::Map(id, key)) => {
                if let Some(name) = key.take() {
                    doc.meter.member(false, doc.values.object_len(*id))?;
                    doc.values.try_set(*id, name, value)?;
                } else if let Value::Text(name) = value {
                    if doc.values.object_get(*id, name).is_some() {
                        self.error(b"Map keys must be unique", self.start);
                    } else {
                        *key = Some(name);
                        self.phase = Phase::Colon;
                    }
                } else {
                    self.error(b"Expected a scalar key", self.start);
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
            if matches!(b, b'\r' | b'\n')
                || (flow && b",]}".contains(&b))
                || (b == b'#' && self.at > self.end)
                || (b == b':' && (self.key() || !flow) && separated(rest.get(1..).unwrap_or_default(), flow))
            {
                break;
            }
            let (cp, len) = next_utf8_recovery(rest);
            self.at += len;
            self.units += 1 + u64::from(cp > 0xffff);
            if !matches!(b, b' ' | b'\t') { self.end = self.at; }
        }
        if self.at >= limit { return Ok(None); }
        let raw = src.get(self.start..self.end).unwrap_or_default();
        let units = self.units.saturating_sub(self.at.saturating_sub(self.end) as u64);
        let implicit = if self.force_text || self.key() {
            None
        } else {
            doc.meter.charge(raw.len() as u64)?;
            implicit(raw)
        };
        let value = match implicit {
            Some(v) => v,
            None => text(raw, units, doc)?,
        };
        self.accept(value, doc)
    }

    fn quoted(&mut self, src: &[u8], quote: u8, doc: &mut Doc<'_>) -> Read<Option<Value>> {
        let limit = self.at.saturating_add(BYTE_CHUNK);
        while self.at < limit {
            let rest = src.get(self.at..).unwrap_or_default();
            let Some(&b) = rest.first() else {
                self.error(b"Missing closing quote", self.at);
                break;
            };
            let (cp, len) = if b == quote {
                if quote == b'\'' && rest.get(1) == Some(&quote) {
                    (u32::from(quote), 2)
                } else {
                    self.at += 1;
                    let value = text(&self.decoded, self.units, doc)?;
                    return self.accept(value, doc);
                }
            } else if quote == b'"' && b == b'\\' {
                let Some((cp, n)) = escape(rest.get(1..).unwrap_or_default()) else {
                    self.error(b"Invalid escape sequence", self.at);
                    break;
                };
                (cp, n + 1)
            } else {
                next_utf8_recovery(rest)
            };
            self.units += 1 + u64::from(cp > 0xffff);
            doc.meter.string(self.units)?;
            support::push_cp_utf8(&mut self.decoded, cp)?;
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
                self.comment = false;
            } else if b == b'#' {
                self.comment = true;
            } else if !self.comment && !matches!(b, b' ' | b'\t') {
                return false;
            }
            self.at += 1;
        }
        true
    }

    fn token(&mut self, src: &[u8], doc: &mut Doc<'_>) -> Read<Option<Value>> {
        if self.skip(src) { return Ok(None); }
        let next = src.get(self.at).copied();
        if let Some(top) = self.stack.last().copied() {
            let list = matches!(top, Frame::List(_));
            let close = if list { b']' } else { b'}' };
            let Some(b) = next else {
                let msg: &[u8] = if list { b"Flow sequence must end with a ]" }
                    else { b"Flow map must end with a }" };
                self.error(msg, self.at);
                return Ok(None);
            };
            if matches!(top, Frame::Map(_, Some(_))) {
                if b == b',' || b == close {
                    return self.accept(Value::Null, doc);
                }
                if matches!(self.phase, Phase::Colon) {
                    if b == b':' {
                        self.at += 1;
                        self.phase = Phase::Start;
                    } else {
                        self.error(b"Missing : between flow map key and value", self.at);
                    }
                    return Ok(None);
                }
            }
            if b == close {
                self.at += 1;
                self.stack.pop();
                let value = match top {
                    Frame::List(id) => Value::Array(id),
                    Frame::Map(id, _) => Value::Object(id),
                };
                return self.accept(value, doc);
            }
            if matches!(self.phase, Phase::Comma) {
                if b == b',' {
                    self.at += 1;
                    self.phase = Phase::Start;
                } else {
                    self.error(b"Missing , between flow collection items", self.at);
                }
                return Ok(None);
            }
            if matches!(b, b',' | b']' | b'}') {
                self.error(b"Unexpected flow collection indicator", self.at);
                return Ok(None);
            }
        }
        self.start = self.at;
        self.units = 0;
        match next {
            Some(b'[' | b'{') if self.key() => self.error(b"Expected a scalar key", self.at),
            Some(b @ (b'[' | b'{')) => {
                doc.meter.depth(self.depth.saturating_add(self.stack.len() as u64 + 1))?;
                let frame = if b == b'[' { Frame::List(doc.values.try_array()?) }
                    else { Frame::Map(doc.values.try_object()?, None) };
                self.stack.try_push(frame)?;
                self.force_text = false;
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
                Phase::Quote(q) => self.quoted(src, q, doc)?,
                _ => self.token(src, doc)?,
            };
            if let Some(value) = value { return Ok(Some((value, self.at))); }
        }
        Ok(None)
    }
}
