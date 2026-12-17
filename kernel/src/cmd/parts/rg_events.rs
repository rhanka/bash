//! L16d S6. R5 owns counters and retains the input and spans across yields.
use crate::cmd::{support, CmdCtx};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::limits::I_ARRAY_ELEMENTS;
use crate::mem::KChunks;
use crate::regex::{decode_scalar, Span, RAW_BYTE_BASE};

#[derive(Default, Clone, Copy)]
pub struct Stats {
    pub searches: u64,
    pub files_matched: u64,
    pub bytes_searched: u64,
    // Both reported counts use the selected mode's count, even for --count-matches.
    pub matches: u64,
}

struct Sink<'a, 'b> {
    ctx: &'a CmdCtx<'b>,
    out: &'a mut KChunks,
}

// The sandbox virtual clock does not advance during search.
const TIME: &[u8] = br#"{"secs":0,"nanos":0,"human":"0s"}"#;

impl Sink<'_, '_> {
    fn put(&mut self, bytes: &[u8]) -> Result<(), Fail> {
        support::check_out_len(self.ctx, "rg", self.out.len().saturating_add(bytes.len() as u64))?;
        self.out.try_append(bytes)?;
        Ok(())
    }

    fn number(&mut self, n: u64) -> Result<(), Fail> {
        self.put(support::fmt_u64(n, &mut [0; 20]))
    }

    fn stats(&mut self, s: Stats, json: bool) -> Result<(), Fail> {
        if json {
            self.put(br#","stats":{"elapsed":"#)?;
            self.put(TIME)?;
            self.put(br#","searches":"#)?;
            self.number(s.searches)?;
            self.put(br#","searches_with_match":"#)?;
            self.number(s.files_matched)?;
            self.put(br#","bytes_searched":"#)?;
            self.number(s.bytes_searched)?;
            self.put(br#","bytes_printed":0,"matched_lines":"#)?;
            self.number(s.matches)?;
            self.put(br#","matches":"#)?;
            self.number(s.matches)?;
            self.put(b"}}}\n")
        } else {
            self.put(b"\n")?;
            self.number(s.matches)?;
            self.put(b" matches\n")?;
            self.number(s.matches)?;
            self.put(b" matched lines\n")?;
            self.number(s.files_matched)?;
            self.put(b" files contained matches\n")?;
            self.number(s.searches)?;
            self.put(b" files searched\n")?;
            self.number(s.bytes_searched)?;
            self.put(b" bytes searched\n")
        }
    }
}

// Stop at a scalar boundary, even when a window ends in a continuation byte.
fn window(bytes: &[u8]) -> &[u8] {
    if bytes.len() <= BYTE_CHUNK { return bytes; }
    let mut end = BYTE_CHUNK;
    for _ in 0..3 {
        if !bytes.get(end).is_some_and(|b| b & 0xc0 == 0x80) { break; }
        end -= 1;
    }
    bytes.get(..end).unwrap_or_default()
}

impl Sink<'_, '_> {
    // Copy runs between escapes directly into the bounded output.
    fn escape(&mut self, bytes: &[u8]) -> Result<(), Fail> {
        let (mut start, mut pos) = (0, 0);
        while pos < bytes.len() {
            let (cp, len) = decode_scalar(bytes, pos);
            let control;
            let escaped: &[u8] = match cp {
                8 => b"\\b", 9 => b"\\t", 10 => b"\\n", 12 => b"\\f", 13 => b"\\r",
                34 => b"\\\"", 92 => b"\\\\",
                0..=31 => {
                    let lo = (cp & 15) as u8;
                    control = [b'\\', b'u', b'0', b'0', b'0' + (cp >> 4) as u8,
                        if lo < 10 { b'0' + lo } else { b'a' + lo - 10 }];
                    &control
                }
                RAW_BYTE_BASE.. => "�".as_bytes(),
                _ => { pos += len; continue; }
            };
            self.put(bytes.get(start..pos).ok_or(Fail::Arguments)?)?;
            self.put(escaped)?;
            pos += len;
            start = pos;
        }
        self.put(bytes.get(start..).ok_or(Fail::Arguments)?)
    }
}
