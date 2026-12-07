//! Formatting and counters for `wc` (spec L9b-1 §5.4).
use super::fmt_u64;
use crate::fiber::Fail;
use crate::mem::KChunks;

#[derive(Clone, Copy, Default)]
pub(crate) struct WcMask { pub lines: bool, pub words: bool, pub chars: bool, pub bytes: bool }

#[derive(Clone, Copy, Default)]
pub(crate) struct WcCounts { pub operand: Option<usize>, pub lines: u64, pub words: u64, pub chars: u64, pub bytes: u64 }

impl WcCounts {
    pub(crate) fn add(&mut self, o: &Self) {
        self.lines = self.lines.saturating_add(o.lines);
        self.words = self.words.saturating_add(o.words);
        self.chars = self.chars.saturating_add(o.chars);
        self.bytes = self.bytes.saturating_add(o.bytes);
    }
    pub(crate) fn max_selected(&self, m: WcMask) -> u64 {
        let mut mx = 0u64;
        if m.lines { mx = mx.max(self.lines); }
        if m.words { mx = mx.max(self.words); }
        if m.chars { mx = mx.max(self.chars); }
        if m.bytes { mx = mx.max(self.bytes); }
        mx
    }
}

pub(crate) fn digits(n: u64) -> usize {
    let mut buf = [0u8; 20];
    fmt_u64(n, &mut buf).len()
}

pub(crate) fn push_wc_line(out: &mut KChunks, c: &WcCounts, m: WcMask, w: usize, name: Option<&[u8]>) -> Result<(), Fail> {
    let mut first = true;
    let mut num = [0u8; 20];
    for (on, val) in [(m.lines, c.lines), (m.words, c.words), (m.chars, c.chars), (m.bytes, c.bytes)] {
        if !on { continue; }
        if !first { out.try_append(b" ")?; }
        first = false;
        let s = fmt_u64(val, &mut num);
        for _ in 0..w.saturating_sub(s.len()) { out.try_append(b" ")?; }
        out.try_append(s)?;
    }
    if let Some(n) = name { out.try_append(b" ")?; out.try_append(n)?; }
    out.try_append(b"\n")?;
    Ok(())
}
