//! The spelling of one text payload (L15a-1 §5.2, §8 V-L15a1-1): its JSON escapes, its raw bytes under
//! `-r`, and the bounded piece loop that keeps a poll below `PIECE` payload bytes whatever the length.
use super::value::{scalar, TextId, Values};
use super::{emit, Meter, QueryFail};
use crate::mem::{Budget, KChunks, KVec, MemResult};

/// Payload bytes escaped into one staged append.
const PIECE: usize = 512;
/// Lowercase hexadecimal digits of `\uXXXX`.
const HEX: &[u8; 16] = b"0123456789abcdef";
/// U+FFFD, the raw rendering of an isolated surrogate (§8 V-L15a1-1).
const REPLACEMENT: [u8; 3] = [0xEF, 0xBF, 0xBD];

/// The text payload being written: the value it comes from while it lasts, the offset the next piece
/// starts at, and the buffer one piece is spelled into.
pub(crate) struct Text {
    id: Option<TextId>,
    at: usize,
    quoted: bool,
    piece: KVec<u8>,
}

impl Text {
    pub(crate) fn new(budget: &Budget) -> Text {
        Text {
            id: None,
            at: 0,
            quoted: false,
            piece: KVec::new_in(budget),
        }
    }

    /// Starts the payload of `id`: its opening quote, or nothing when `-r` renders a root string (§5.2).
    /// An empty payload is complete as soon as it starts.
    pub(crate) fn start(
        &mut self,
        id: TextId,
        quoted: bool,
        values: &Values,
        out: &mut KChunks,
        meter: &mut Meter,
    ) -> Result<(), QueryFail> {
        self.quoted = quoted;
        self.at = 0;
        if quoted {
            emit::put(out, meter, b"\"")?;
        }
        let empty = values.text(id).is_empty();
        self.id = match empty {
            true => None,
            false => Some(id),
        };
        match quoted && empty {
            true => emit::put(out, meter, b"\""),
            false => Ok(()),
        }
    }

    /// Whether a payload is still being written.
    pub(crate) fn pending(&self) -> bool {
        self.id.is_some()
    }

    /// Writes the next bounded piece and, once the payload ends, its closing quote.
    pub(crate) fn step(&mut self, values: &Values, out: &mut KChunks, meter: &mut Meter) -> Result<(), QueryFail> {
        let Some(id) = self.id else { return Ok(()) };
        let bytes = values.text(id);
        let next = text_piece(bytes, self.at, !self.quoted, out, meter, &mut self.piece)?;
        self.id = match next < bytes.len() {
            true => Some(id),
            false => None,
        };
        self.at = next;
        Ok(())
    }
}

/// Writes one bounded piece of the payload `bytes` from `at`, through `piece`; returns the offset the
/// next piece starts at, and writes the closing quote when the payload ends. `raw` emits the bytes
/// themselves, which is only what `-r` does to a root string (§5.2).
fn text_piece(
    bytes: &[u8],
    at: usize,
    raw: bool,
    out: &mut KChunks,
    meter: &mut Meter,
    piece: &mut KVec<u8>,
) -> Result<usize, QueryFail> {
    piece.clear();
    let mut pos = at;
    while pos < bytes.len() && piece.len() < PIECE {
        pos += match raw {
            true => raw_unit(bytes, pos, piece)?,
            false => escape_unit(bytes, pos, piece)?,
        };
    }
    emit::put(out, meter, piece.as_slice())?;
    if pos < bytes.len() || raw {
        return Ok(pos);
    }
    emit::put(out, meter, b"\"")?;
    Ok(pos)
}

/// Appends the JSON spelling of one scalar of `bytes[pos..]`; returns the payload bytes consumed
/// (§5.2: quote, backslash, U+0000–001F and isolated surrogates).
fn escape_unit(bytes: &[u8], pos: usize, out: &mut KVec<u8>) -> MemResult<usize> {
    let (cp, len) = scalar(bytes, pos);
    let short: &[u8] = match cp {
        0x08 => b"\\b",
        0x09 => b"\\t",
        0x0A => b"\\n",
        0x0C => b"\\f",
        0x0D => b"\\r",
        0x22 => b"\\\"",
        0x5C => b"\\\\",
        _ => b"",
    };
    if !short.is_empty() {
        out.try_extend_from_slice(short)?;
    } else if cp < 0x20 || (0xD800..0xE000).contains(&cp) {
        let mut buf = [b'\\', b'u', b'0', b'0', b'0', b'0'];
        for (k, shift) in [12u32, 8, 4, 0].into_iter().enumerate() {
            let digit = HEX
                .get(((cp >> shift) & 0xF) as usize)
                .copied()
                .unwrap_or(b'0');
            buf[2 + k] = digit;
        }
        out.try_extend_from_slice(&buf)?;
    } else {
        out.try_extend_from_slice(bytes.get(pos..pos + len).unwrap_or_default())?;
    }
    Ok(len)
}

/// Appends the raw bytes of one scalar of `bytes[pos..]`; an isolated surrogate becomes U+FFFD
/// (§8 V-L15a1-1). Returns the payload bytes consumed.
fn raw_unit(bytes: &[u8], pos: usize, out: &mut KVec<u8>) -> MemResult<usize> {
    let (cp, len) = scalar(bytes, pos);
    if (0xD800..0xE000).contains(&cp) {
        out.try_extend_from_slice(&REPLACEMENT)?;
    } else {
        out.try_extend_from_slice(bytes.get(pos..pos + len).unwrap_or_default())?;
    }
    Ok(len)
}
