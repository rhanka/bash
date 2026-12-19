//! Resumable ANSI-C `$'...'` decoding and UTF-8/Latin-1 byte helpers.
//! Each step decodes one byte or escape in O(1) space so compilation stays within SCAN_STEP.
use super::{KBytes, MemError};

/// Byte length of one valid UTF-8 scalar at the start of `s`, or 1 for invalid UTF-8.
pub(super) fn utf8_len(s: &[u8]) -> usize {
    match s.first().copied() {
        None => 0,
        Some(b) if b < 0x80 => 1,
        Some(_) => s.get(..s.len().min(4)).unwrap_or(b"").utf8_chunks().next()
            .and_then(|c| c.valid().chars().next()).map_or(1, char::len_utf8),
    }
}

/// Streaming `\xHH` UTF-8 decoder with per-byte Latin-1 recovery (`U+00XX`).
#[derive(Clone, Copy, Default)]
pub(super) struct AnsiRun { buf: [u8; 4], len: u8 }

fn push_latin1(b: u8, out: &mut KBytes) -> Result<(), MemError> {
    if b < 0x80 { out.try_push(b) } else { out.try_extend_from_slice(&[0xC0 | (b >> 6), 0x80 | (b & 0x3F)]) }
}

fn lead_len(b: u8) -> u8 {
    match b { 0x00..=0x7F => 1, 0xC2..=0xDF => 2, 0xE0..=0xEF => 3, 0xF0..=0xF4 => 4, _ => 0 }
}

fn valid_cont(b0: u8, idx: u8, b: u8) -> bool {
    match (idx, b0) {
        (1, 0xE0) => matches!(b, 0xA0..=0xBF), (1, 0xED) => matches!(b, 0x80..=0x9F),
        (1, 0xF0) => matches!(b, 0x90..=0xBF), (1, 0xF4) => matches!(b, 0x80..=0x8F),
        (1..=3, _) => matches!(b, 0x80..=0xBF), _ => false,
    }
}

impl AnsiRun {
    pub(super) fn flush(&mut self, out: &mut KBytes) -> Result<(), MemError> {
        for i in 0..usize::from(self.len) { if let Some(&b) = self.buf.get(i) { push_latin1(b, out)?; } }
        self.len = 0; Ok(())
    }
    fn push(&mut self, byte: u8, out: &mut KBytes) -> Result<(), MemError> {
        if self.len > 0 {
            let b0 = self.buf[0];
            if valid_cont(b0, self.len, byte) {
                if let Some(slot) = self.buf.get_mut(usize::from(self.len)) { *slot = byte; }
                self.len += 1;
                if self.len == lead_len(b0) {
                    out.try_extend_from_slice(self.buf.get(..usize::from(self.len)).unwrap_or(b""))?;
                    self.len = 0;
                }
                return Ok(());
            }
            self.flush(out)?;
        }
        match lead_len(byte) { 1 => out.try_push(byte), 0 => push_latin1(byte, out), _ => { self.buf[0] = byte; self.len = 1; Ok(()) } }
    }
}

fn parse_hex(rem: &[u8], max: usize) -> Option<(u32, usize)> {
    let inspect = rem.get(..rem.len().min(max)).unwrap_or(b"");
    let hex_len = inspect.iter().take_while(|b| b.is_ascii_hexdigit()).count();
    if hex_len == 0 { return None; }
    let mut val = 0u32;
    for &d in inspect.iter().take(hex_len) {
        val = val * 16 + u32::from(match d { b'0'..=b'9' => d - b'0', b'a'..=b'f' => d - b'a' + 10, _ => d - b'A' + 10 });
    }
    Some((val, inspect.len()))
}

/// Decodes one byte or escape from `rem` (at most 6 bytes needed); returns bytes consumed.
pub(super) fn decode_ansic_step(rem: &[u8], run: &mut AnsiRun, out: &mut KBytes) -> Result<usize, MemError> {
    let Some(&b) = rem.first() else { return Ok(0); };
    if b != b'\\' { run.flush(out)?; out.try_push(b)?; return Ok(1); }
    let Some(&next) = rem.get(1) else { run.flush(out)?; out.try_push(b'\\')?; return Ok(1); };
    if next == b'x' {
        if let Some((val, used)) = parse_hex(rem.get(2..).unwrap_or(b""), 2) { run.push(val as u8, out)?; return Ok(2 + used); }
        run.flush(out)?; out.try_extend_from_slice(b"\\x")?; return Ok(2);
    }
    run.flush(out)?;
    match next {
        b'a' | b'b' | b'e' | b'E' | b'f' | b'n' | b'r' | b't' | b'v' | b'\\' | b'\'' | b'"' => {
            let c = match next { b'a' => 7, b'b' => 8, b'e' | b'E' => 27, b'f' => 12, b'n' => 10, b'r' => 13, b't' => 9, b'v' => 11, _ => next };
            out.try_push(c)?; Ok(2)
        }
        b'u' => if let Some((val, used)) = parse_hex(rem.get(2..).unwrap_or(b""), 4) {
            let mut enc = [0u8; 4];
            out.try_extend_from_slice(char::from_u32(val).unwrap_or(char::REPLACEMENT_CHARACTER).encode_utf8(&mut enc).as_bytes())?;
            Ok(2 + used)
        } else { out.try_extend_from_slice(b"\\u")?; Ok(2) },
        b'0'..=b'7' => {
            let (mut n, mut val) = (0usize, 0u32);
            for &d in rem.get(1..).unwrap_or(b"").iter().take(3) { if !matches!(d, b'0'..=b'7') { break; } val = val * 8 + u32::from(d - b'0'); n += 1; }
            push_latin1((val & 0xFF) as u8, out)?; Ok(1 + n)
        }
        b'c' => if let Some(&ch) = rem.get(2) { out.try_push(ch & 0x1F)?; Ok(3) } else { out.try_push(b'\'' & 0x1F)?; Ok(2) },
        other => { out.try_extend_from_slice(&[b'\\', other])?; Ok(2) }
    }
}
