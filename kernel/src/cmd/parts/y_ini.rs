//! INI for yq (L15b-3 §5.1). Offsets and arena IDs survive a yield.
use super::y_format::Doc;
use crate::cmd::jq_core::{emit, Meter, Next, ObjectId, QueryFail, Style, TextId, Value, Writer};
use crate::fiber::BYTE_CHUNK;
use crate::mem::{KBytes, KChunks, KVec, MemError};

type Result<T> = core::result::Result<T, QueryFail>;

#[derive(Default, Clone, Copy)]
struct Span {
    at: usize,
    end: usize,
}

impl Span {
    fn bytes<'a>(&self, input: &'a [u8]) -> &'a [u8] {
        input.get(self.at..self.end).unwrap_or_default()
    }
}

#[derive(Default)]
struct Row {
    key: Span,
    value: Option<Span>,
    quote: Option<u8>,
    escaped: bool,
    comment: bool,
}

impl Row {
    // Retain only significant bounds, even across long runs of spaces.
    fn scan(&mut self, at: usize, b: u8) {
        if self.comment { return; }
        let key = self.value.is_none();
        let field = self.value.as_mut().unwrap_or(&mut self.key);
        let first = field.end == 0;
        if self.escaped {
            self.escaped = false;
        } else if b == b'\\' {
            self.escaped = true;
        } else if let Some(q) = self.quote {
            if b == q { self.quote = None; }
        } else if first && matches!(b, b'"' | b'\'') {
            self.quote = Some(b);
        } else if matches!(b, b';' | b'#') {
            self.comment = true;
            return;
        } else if b == b'=' && key {
            self.value = Some(Span::default());
            return;
        } else if b.is_ascii_whitespace() {
            return;
        }
        if first { field.at = at; }
        field.end = at + 1;
    }
}

fn unicode(tail: &[u8]) -> Option<(char, usize)> {
    let unit = |bytes: &[u8]| {
        let digits = core::str::from_utf8(bytes.strip_prefix(b"\\u")?.get(..4)?).ok()?;
        u16::from_str_radix(digits, 16).ok()
    };
    let hi = unit(tail)?;
    let lo = tail.get(6..).and_then(unit).filter(|n| (0xdc00..=0xdfff).contains(n));
    let pair = (0xd800..=0xdbff).contains(&hi) && lo.is_some();
    let ch = char::decode_utf16(core::iter::once(hi).chain(lo)).next()?.unwrap_or(char::REPLACEMENT_CHARACTER);
    Some((ch, if pair { 12 } else { 6 }))
}

fn character(tail: &[u8], quoted: bool, section: bool) -> (char, usize) {
    if let [b'\\', b, ..] = tail {
        match b {
            b';' | b'#' | b'\\' => return (char::from(*b), 2),
            b'.' if section => return ('.', 2),
            b'u' if quoted => if let Some(decoded) = unicode(tail) { return decoded; },
            _ if quoted => {
                let c = match b {
                    b'n' => '\n', b'r' => '\r', b't' => '\t', b'b' => '\x08', b'f' => '\x0c',
                    b'"' | b'\'' | b'/' => char::from(*b),
                    _ => return ('\\', 1),
                };
                return (c, 2);
            }
            _ => {}
        }
    }
    let head = tail.get(..4).unwrap_or(tail);
    let c = head.utf8_chunks().next().and_then(|s| s.valid().chars().next());
    c.map_or((char::REPLACEMENT_CHARACTER, 1), |c| (c, c.len_utf8()))
}

#[derive(Default)]
struct Field {
    span: Span,
    quoted: bool,
    units: u64,
}

impl Field {
    fn new(mut span: Span, input: &[u8]) -> Self {
        let bytes = span.bytes(input);
        let quoted = bytes.len() >= 2 && matches!(bytes.first(), Some(b'"' | b'\''))
            && bytes.first() == bytes.last();
        if quoted { span.at += 1; span.end -= 1; }
        Self { span, quoted, units: 0 }
    }

    // A dot ends a section component. Each completed component is interned
    // separately so neither huge paths nor payloads need a line-sized copy.
    fn step(&mut self, input: &[u8], section: bool, buf: &mut KBytes, meter: &mut Meter)
        -> Result<Option<bool>> {
        meter.charge(BYTE_CHUNK as u64)?;
        let start = self.span.at;
        while self.span.at - start < BYTE_CHUNK {
            let tail = self.span.bytes(input);
            if tail.is_empty() { return Ok(Some(true)); }
            if section && tail.starts_with(b".") {
                self.span.at += 1;
                return Ok(Some(false));
            }
            let (ch, width) = character(tail, self.quoted, section);
            self.units += ch.len_utf16() as u64;
            meter.string(self.units)?;
            buf.try_extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes())?;
            self.span.at += width;
        }
        Ok(None)
    }

    fn intern(&self, buf: &[u8], doc: &mut Doc<'_>) -> Result<TextId> {
        doc.meter.charge(2 * buf.len() as u64)?;
        let units = u32::try_from(self.units).map_err(|_| MemError::Overflow)?;
        Ok(doc.values.try_text(buf, units)?)
    }
}
