//! JSON decoding (L15a-1 §5.2): source transcoding, the stream scanner and the iterative parser.
//! A source is scanned into candidate roots: a container at its balanced closer, a string at its
//! closing quote, a literal or a number at the end of its run. Each candidate is parsed with an
//! explicit stack, so nesting never reaches the Rust stack; positions are zero-based UTF-16 offsets
//! with one-based line and column, relative to the candidate.
use super::value::{ArrayId, ObjectId, TextId, Value, Values};
use super::{Meter, Next, QueryFail};
use crate::fiber::Fail;
use crate::mem::{Budget, KBytes, KVec, MemError, MemResult};

/// Keep individual growth requests in source order so allocation failures stay reproducible.
#[inline(never)]
pub(super) fn message(budget: &Budget, parts: &[&[u8]]) -> QueryFail {
    let mut out = KBytes::new_in(budget);
    for part in parts {
        if let Err(e) = out.try_extend_from_slice(part) { return QueryFail::from(e) }
    }
    QueryFail::Parse(out)
}

/// Builds a diagnostic from fixed parts and decimal numbers; no `core::fmt` in the core.
pub(crate) struct Parts {
    out: KBytes,
}

impl Parts {
    pub(crate) fn bytes(&mut self, b: &[u8]) -> MemResult<()> {
        self.out.try_extend_from_slice(b)
    }

    pub(crate) fn number(&mut self, n: u64) -> MemResult<()> {
        let mut buf = [0u8; 20];
        self.out.try_extend_from_slice(crate::cmd::support::fmt_u64(n, &mut buf))
    }
}

pub(crate) fn build(budget: &Budget, fill: impl FnOnce(&mut Parts) -> MemResult<()>) -> QueryFail {
    let mut parts = Parts { out: KBytes::new_in(budget) };
    match fill(&mut parts) {
        Ok(()) => QueryFail::Parse(parts.out),
        Err(e) => QueryFail::Fail(Fail::Mem(e)),
    }
}

fn fail_pos(src: &[u8], base: usize, at: usize, msg: &[u8], budget: &Budget) -> QueryFail {
    let (units, line, column) = position(src, base, at);
    build(budget, |p| {
        p.bytes(msg)?;
        if !msg.ends_with(b"JSON") {
            p.bytes(b" in JSON")?;
        }
        p.bytes(b" at position ")?;
        p.number(units)?;
        p.bytes(b" (line ")?;
        p.number(line)?;
        p.bytes(b" column ")?;
        p.number(column)?;
        p.bytes(b")")
    })
}

fn fail_src(src: &[u8], at: usize, msg: &[u8], budget: &Budget) -> QueryFail {
    let units = position(src, 0, at).0;
    build(budget, |p| {
        p.bytes(msg)?;
        p.bytes(b" at position ")?;
        p.number(units)
    })
}

/// The UTF-16 length, one-based line and one-based column of `src[base..at]`.
fn position(src: &[u8], base: usize, at: usize) -> (u64, u64, u64) {
    let (mut units, mut line, mut column) = (0u64, 1u64, 1u64);
    for &b in src.get(base..at).unwrap_or(&[]) {
        match b {
            b'\n' => {
                units += 1;
                line += 1;
                column = 1;
            }
            0x80..=0xBF => {}
            // A four-byte sequence is an astral scalar: two UTF-16 units at its lead byte.
            0xF0..=0xF7 => {
                units += 2;
                column += 2;
            }
            _ => {
                units += 1;
                column += 1;
            }
        }
    }
    (units, line, column)
}

/// Up to ten code units from `at`, through the first whitespace (§5.2 stream boundary). The boundary
/// is counted in UTF-16 units, so it may cut an astral scalar in two: the slice then stops before it
/// and the split carries the high surrogate just-bash keeps.
fn excerpt(src: &[u8], at: usize) -> (&[u8], Option<u32>) {
    let mut end = at;
    let mut taken = 0u64;
    while end < src.len() && taken < 10 {
        let Some((cp, len)) = cp_at(src, end) else { break };
        if ws_cp(cp) {
            break;
        }
        if taken + if cp >= 0x10000 { 2 } else { 1 } > 10 {
            return (src.get(at..end).unwrap_or(&[]), Some(0xD800 + ((cp - 0x10000) >> 10)));
        }
        taken += if cp >= 0x10000 { 2 } else { 1 };
        end += len;
    }
    (src.get(at..end).unwrap_or(&[]), None)
}

/// One scalar of valid UTF-8 at `pos`; the scanner's source is always valid UTF-8.
fn cp_at(src: &[u8], pos: usize) -> Option<(u32, usize)> {
    src.get(pos..).map(crate::num::next_utf8_recovery)
}

/// ECMAScript whitespace (§5.2): the stream boundary and outer whitespace of `Single`.
fn ws_cp(cp: u32) -> bool {
    matches!(cp, 0x09..=0x0D | 0x20 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF)
}

fn hex(b: u8) -> Option<u32> {
    match b {
        b'0'..=b'9' => Some(u32::from(b - b'0')),
        b'a'..=b'f' => Some(u32::from(b - b'a') + 10),
        b'A'..=b'F' => Some(u32::from(b - b'A') + 10),
        _ => None,
    }
}

/// Appends one code point as UTF-8, or as its three-byte WTF-8 form for an isolated surrogate (§4.1).
fn push_cp(out: &mut KBytes, cp: u32) -> MemResult<()> {
    if (0xD800..0xE000).contains(&cp) {
        let bytes = [0xE0 | (cp >> 12) as u8, 0x80 | ((cp >> 6) & 0x3F) as u8, 0x80 | (cp & 0x3F) as u8];
        return out.try_extend_from_slice(&bytes);
    }
    crate::cmd::support::push_cp_utf8(out, cp)
}
/// The parser of one candidate: `src[base..end]`, diagnostics relative to `base`.
struct Parser<'a> {
    src: &'a [u8],
    base: usize,
    pos: usize,
    end: usize,
    stack: KVec<Frame>,
}

#[derive(Clone, Copy)]
enum Frame {
    Array(ArrayId),
    Object(ObjectId, TextId),
}

impl Parser<'_> {
    fn ws(&mut self) {
        while matches!(self.src.get(self.pos), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn digit(&mut self) -> bool {
        if matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
            return true;
        }
        false
    }

    fn token(&self, budget: &Budget) -> QueryFail {
        let src = self.src;
        let (_, len) = cp_at(src, self.pos).unwrap_or((0, 1));
        build(budget, |p| {
            p.bytes(b"Unexpected token '")?;
            p.bytes(src.get(self.pos..self.pos + len).unwrap_or(&[]))?;
            p.bytes(b"', \"")?;
            p.bytes(src.get(self.base..self.end).unwrap_or(&[]))?;
            p.bytes(b"\" is not valid JSON")
        })
    }

    fn hex4(&mut self, budget: &Budget) -> Result<u32, QueryFail> {
        let mut cp = 0u32;
        for _ in 0..4 {
            match self.src.get(self.pos).copied().and_then(hex) {
                Some(d) => {
                    cp = cp * 16 + d;
                    self.pos += 1;
                }
                None => return Err(fail_pos(self.src, self.base, self.pos, b"Bad Unicode escape", budget)),
            }
        }
        Ok(cp)
    }

    /// Consumes `\uDC00`-`\uDFFF` after a high surrogate, leaving the position untouched otherwise.
    fn low_surrogate(&mut self) -> Option<u32> {
        let mut cp = 0u32;
        for i in 0..6 {
            let c = *self.src.get(self.pos + i)?;
            if (i == 0 && c == b'\\') || (i == 1 && c == b'u') {
                continue;
            }
            cp = cp * 16 + hex(c)?;
        }
        if !(0xDC00..0xE000).contains(&cp) {
            return None;
        }
        self.pos += 6;
        Some(cp)
    }

    /// `Unexpected token '<c>', "<candidate>" is not valid JSON` for a token no value can start with.
    fn string(&mut self, values: &mut Values, meter: &mut Meter) -> Result<TextId, QueryFail> {
        let mut out = KBytes::new_in(values.budget());
        let mut units = 0u64;
        self.pos += 1;
        loop {
            let Some(&b) = self.src.get(self.pos) else {
                let budget = values.budget();
                return Err(fail_pos(self.src, self.base, self.pos, b"Unterminated string", budget));
            };
            match b {
                b'"' => {
                    self.pos += 1;
                    let len = u32::try_from(units).map_err(|_| QueryFail::Fail(Fail::Mem(MemError::Overflow)))?;
                    return Ok(values.try_text(&out, len)?);
                }
                b'\\' => {
                    self.pos += 1;
                    units += 1;
                    meter.string(units)?;
                    let Some(&e) = self.src.get(self.pos) else {
                        let budget = values.budget();
                        return Err(fail_pos(self.src, self.base, self.pos, b"Unterminated string", budget));
                    };
                    let byte = match e {
                        b'"' | b'\\' | b'/' => e,
                        b'b' => 8,
                        b'f' => 12,
                        b'n' => 10,
                        b'r' => 13,
                        b't' => 9,
                        b'u' => {
                            self.pos += 1;
                            let cp = self.hex4(values.budget())?;
                            let code = match self.low_surrogate() {
                                Some(low) => {
                                    units += 1;
                                    meter.string(units)?;
                                    0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00)
                                }
                                None => cp,
                            };
                            push_cp(&mut out, code)?;
                            continue;
                        }
                        _ => {
                            let budget = values.budget();
                            return Err(fail_pos(self.src, self.base, self.pos, b"Bad escaped character", budget));
                        }
                    };
                    out.try_push(byte)?;
                    self.pos += 1;
                }
                _ => {
                    let (_, len) = cp_at(self.src, self.pos).unwrap_or((0, 1));
                    let add = if len == 4 { 2 } else { 1 };
                    meter.string(units + add)?;
                    out.try_extend_from_slice(self.src.get(self.pos..self.pos + len).unwrap_or(&[]))?;
                    self.pos += len;
                    units += add;
                }
            }
        }
    }

    /// Four hexadecimal digits of a `\u` escape, or the position of the first one that is not.
    fn number(&mut self, budget: &Budget) -> Result<f64, QueryFail> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(fail_pos(self.src, self.base, self.pos, b"No number after minus sign", budget));
            }
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(fail_pos(self.src, self.base, self.pos, b"Unexpected number", budget));
                }
            }
            Some(b'1'..=b'9') => while self.digit() {},
            _ => return Err(fail_pos(self.src, self.base, self.pos, b"Unexpected number", budget)),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !self.digit() {
                return Err(fail_pos(self.src, self.base, self.pos, b"Unterminated fractional number", budget));
            }
            while self.digit() {}
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !self.digit() {
                return Err(fail_pos(self.src, self.base, self.pos, b"Exponent part is missing a number", budget));
            }
            while self.digit() {}
        }
        match crate::num::parse_f64_strict(self.src.get(start..self.pos).unwrap_or(&[])) {
            Some(v) => Ok(v),
            None => Err(fail_pos(self.src, self.base, start, b"Unexpected number", budget)),
        }
    }

    /// `"name"` and the `:` after it, leaving the position on the value.
    fn key(&mut self, values: &mut Values, meter: &mut Meter) -> Result<TextId, QueryFail> {
        self.ws();
        if self.peek() != Some(b'"') {
            let budget = values.budget();
            return Err(fail_pos(self.src, self.base, self.pos, b"Expected double-quoted property name", budget));
        }
        let key = self.string(values, meter)?;
        self.ws();
        if self.peek() != Some(b':') {
            let budget = values.budget();
            return Err(fail_pos(self.src, self.base, self.pos, b"Expected ':' after property name", budget));
        }
        self.pos += 1;
        Ok(key)
    }

    fn literal(&mut self, word: &[u8], value: Value, budget: &Budget) -> Result<Option<Value>, QueryFail> {
        if self.src.get(self.pos..self.pos + word.len()) == Some(word) {
            self.pos += word.len();
            return Ok(Some(value));
        }
        Err(self.token(budget))
    }

    /// Reads the start of a value: `Some` when it is complete, `None` when the member of a container
    /// it just opened comes next.
    fn open(&mut self, values: &mut Values, meter: &mut Meter) -> Result<Option<Value>, QueryFail> {
        self.ws();
        let Some(&b) = self.src.get(self.pos) else {
            let budget = values.budget();
            return Err(fail_pos(self.src, self.base, self.pos, b"Unexpected end of JSON input", budget));
        };
        match b {
            b'[' => {
                self.pos += 1;
                meter.depth(self.stack.len() as u64 + 1)?;
                let id = values.try_array()?;
                self.ws();
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Ok(Some(Value::Array(id)));
                }
                self.stack.try_push(Frame::Array(id))?;
                Ok(None)
            }
            b'{' => {
                self.pos += 1;
                meter.depth(self.stack.len() as u64 + 1)?;
                let id = values.try_object()?;
                self.ws();
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Ok(Some(Value::Object(id)));
                }
                let key = self.key(values, meter)?;
                self.stack.try_push(Frame::Object(id, key))?;
                Ok(None)
            }
            b'"' => Ok(Some(Value::Text(self.string(values, meter)?))),
            b't' => self.literal(b"true", Value::Bool(true), values.budget()),
            b'f' => self.literal(b"false", Value::Bool(false), values.budget()),
            b'n' => self.literal(b"null", Value::Null, values.budget()),
            b'-' | b'0'..=b'9' => Ok(Some(Value::Num(self.number(values.budget())?))),
            _ => Err(self.token(values.budget())),
        }
    }

    fn parse(&mut self, values: &mut Values, meter: &mut Meter) -> Result<Value, QueryFail> {
        let mut value;
        'value: loop {
            match self.open(values, meter)? {
                Some(v) => value = v,
                None => continue 'value,
            }
            loop {
                let Some(top) = self.stack.as_slice().last().copied() else {
                    if self.pos < self.end {
                        let budget = values.budget();
                        return Err(fail_pos(self.src, self.base, self.pos, b"Unexpected non-whitespace character after JSON", budget));
                    }
                    return Ok(value);
                };
                match top {
                    Frame::Array(id) => {
                        meter.member(true, values.array(id).len())?;
                        values.try_push(id, value)?;
                        self.ws();
                        match self.peek() {
                            Some(b',') => {
                                self.pos += 1;
                                continue 'value;
                            }
                            Some(b']') => {
                                self.pos += 1;
                                value = Value::Array(id);
                                self.stack.pop();
                            }
                            _ => {
                                let budget = values.budget();
                                return Err(fail_pos(self.src, self.base, self.pos, b"Expected ',' or ']' after array element", budget));
                            }
                        }
                    }
                    Frame::Object(id, key) => {
                        meter.member(false, values.object_len(id))?;
                        values.try_set(id, key, value)?;
                        self.ws();
                        match self.peek() {
                            Some(b',') => {
                                self.pos += 1;
                                let next = self.key(values, meter)?;
                                if let Some(Frame::Object(_, slot)) = self.stack.as_mut_slice().last_mut() {
                                    *slot = next;
                                }
                                continue 'value;
                            }
                            Some(b'}') => {
                                self.pos += 1;
                                value = Value::Object(id);
                                self.stack.pop();
                            }
                            _ => {
                                let budget = values.budget();
                                return Err(fail_pos(self.src, self.base, self.pos, b"Expected ',' or '}' after property value", budget));
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Whether one source holds a single value or a stream of roots (§4.1).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum JsonMode {
    Single,
    Stream,
}

pub(crate) struct Reader {
    src: KBytes,
    pos: usize,
    mode: JsonMode,
    done: bool,
}

impl Reader {
    /// Transcodes `raw` (one leading BOM stripped; Latin-1 when it is not valid UTF-8) and prepares
    /// the scan of one source.
    pub(crate) fn new(raw: &[u8], mode: JsonMode, budget: &Budget) -> Result<Reader, QueryFail> {
        let raw = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
        let mut src = KBytes::new_in(budget);
        match core::str::from_utf8(raw) {
            Ok(_) => src.try_extend_from_slice(raw)?,
            // Latin-1: every byte is one code point, including bytes of an otherwise valid run.
            Err(_) => {
                for &b in raw {
                    if b < 0x80 {
                        src.try_push(b)?;
                    } else {
                        src.try_extend_from_slice(&[0xC0 | (b >> 6), 0x80 | (b & 0x3F)])?;
                    }
                }
            }
        }
        Ok(Reader { src, pos: 0, mode, done: false })
    }

    /// Advances to the next root. `Single` accepts exactly one root with outer whitespace.
    pub(crate) fn next(&mut self, values: &mut Values, meter: &mut Meter) -> Result<Next<Value>, QueryFail> {
        if self.done {
            return Ok(Next::End);
        }
        let Some((start, end)) = self.candidate(values, meter)? else {
            self.done = true;
            return Ok(Next::End);
        };
        meter.charge((end - start) as u64)?;
        let value = {
            let src = self.src.as_slice();
            let mut parser = Parser { src, base: start, pos: start, end, stack: KVec::new_in(values.budget()) };
            parser.parse(values, meter)?
        };
        self.pos = end;
        if let JsonMode::Single = self.mode {
            self.skip_ws();
            if self.pos < self.src.len() {
                let budget = values.budget();
                let src = self.src.as_slice();
                return Err(fail_src(src, self.pos, b"Unexpected non-whitespace character after JSON", budget));
            }
            self.done = true;
        }
        Ok(Next::Item(value))
    }

    /// The byte range of the next candidate root, or `None` at the end of the source.
    fn candidate(&mut self, values: &mut Values, meter: &mut Meter) -> Result<Option<(usize, usize)>, QueryFail> {
        self.skip_ws();
        let budget = values.budget();
        let start = self.pos;
        let Some(&first) = self.src.as_slice().get(start) else { return Ok(None) };
        match first {
            b'{' | b'[' => self.balanced(start, budget, meter)?,
            b'"' => self.string_end(),
            b'-' | b'0'..=b'9' => {
                let run = b"0123456789+-.eE";
                while matches!(self.src.as_slice().get(self.pos), Some(&b) if run.contains(&b)) {
                    self.pos += 1;
                }
            }
            b't' => self.word(b"true", budget)?,
            b'f' => self.word(b"false", budget)?,
            b'n' => self.word(b"null", budget)?,
            _ => return Err(self.invalid(start, budget)),
        }
        Ok(Some((start, self.pos)))
    }

    /// Consumes a literal, or reports the invalid root start it belongs to.
    fn word(&mut self, word: &[u8], budget: &Budget) -> Result<(), QueryFail> {
        let start = self.pos;
        match self.src.as_slice().get(start..start + word.len()) {
            Some(found) if found == word => {
                self.pos = start + word.len();
                Ok(())
            }
            _ => Err(self.invalid(start, budget)),
        }
    }

    /// Consumes a string root through its closing quote; an unterminated one runs to the source end.
    fn string_end(&mut self) {
        self.pos += 1;
        while let Some(&b) = self.src.as_slice().get(self.pos) {
            match b {
                b'\\' => self.pos += 2,
                b'"' => {
                    self.pos += 1;
                    return;
                }
                _ => self.pos += 1,
            }
        }
        self.pos = self.src.len();
    }

    /// Consumes a container root through its balanced closer, charging depth per opener so an
    /// unclosed over-deep source reports the typed limit and not the allocator (§7).
    fn balanced(&mut self, start: usize, budget: &Budget, meter: &mut Meter) -> Result<(), QueryFail> {
        let mut delims = KVec::new_in(budget);
        let Some(&open) = self.src.as_slice().get(start) else { return Ok(()) };
        meter.depth(1)?;
        delims.try_push(open)?;
        self.pos = start + 1;
        loop {
            let Some(&b) = self.src.as_slice().get(self.pos) else { break };
            match b {
                b'"' => self.string_end(),
                b'{' | b'[' => {
                    meter.depth(delims.len() as u64 + 1)?;
                    delims.try_push(b)?;
                    self.pos += 1;
                }
                b'}' | b']' => {
                    if delims.as_slice().last() != Some(&if b == b'}' { b'{' } else { b'[' }) {
                        let src = self.src.as_slice();
                        return Err(fail_src(src, self.pos, b"Mismatched JSON delimiter", budget));
                    }
                    delims.pop();
                    self.pos += 1;
                    if delims.is_empty() {
                        return Ok(());
                    }
                }
                _ => self.pos += 1,
            }
        }
        let src = self.src.as_slice();
        let units = position(src, 0, src.len()).0;
        Err(build(budget, |p| {
            p.bytes(b"Unexpected end of JSON input at position ")?;
            p.number(units)?;
            p.bytes(b" (unclosed ")?;
            p.bytes(&[open])?;
            p.bytes(b")")
        }))
    }

    fn invalid(&self, start: usize, budget: &Budget) -> QueryFail {
        let src = self.src.as_slice();
        let units = position(src, 0, start).0;
        let (head, split) = excerpt(src, start);
        build(budget, |p| {
            p.bytes(b"Invalid JSON at position ")?;
            p.number(units)?;
            p.bytes(b": unexpected '")?;
            p.bytes(head)?;
            if let Some(high) = split {
                push_cp(&mut p.out, high)?;
            }
            p.bytes(b"'")
        })
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.src.as_slice().get(self.pos) {
            if b < 0x80 {
                if !matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C) {
                    return;
                }
                self.pos += 1;
            } else {
                match cp_at(self.src.as_slice(), self.pos) {
                    Some((cp, len)) if ws_cp(cp) => self.pos += len,
                    _ => return,
                }
            }
        }
    }
}
