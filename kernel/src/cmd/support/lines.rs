//! One line index for the whole-input filters of spec L9b section 4.2 (slice S3):
//! `tac`, `rev`, `nl`, `uniq` and `paste` agree byte for byte on what a line is.
//! The five commands share the `head`/`tail` frame type (`slice::SliceFrame`),
//! so the slice pays no extra frame instantiation and a frame dropped while
//! suspended drops every buffer through the one existing drop glue.
use super::super::CmdCtx;
use super::utf8::Utf8Scan;
use super::Inputs;
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::mem::{Budget, KBytes, KChunks, KVec, MemResult};

/// A line is the half-open byte range `[start, end)` of the input without its `\n`; `had_nl` keeps
/// whether that `\n` was present. An empty input has no line; a final `\n` does not add a line.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct LineIx { pub start: u64, pub end: u64, pub had_nl: bool }

/// Indexes every line of `data`, charging one work unit per 256 bytes scanned through `work`.
/// Test-only: production commands use the flat `index_into` form.
const SCAN_STEP: usize = 16_384;

/// One input line, without its trailing `\n`. `newline` is false for a last line with no `\n`.
pub(crate) struct LineOut {
    pub operand: Option<usize>,
    pub text: KBytes,
    pub newline: bool,
}

pub(crate) enum LineStep {
    Line(LineOut),
    Yield,
    Done,
}

/// Resumable scanner yielding each input's lines in order. Lines never join across inputs.
pub(crate) struct LineScan {
    idx: usize,
    chunk: usize,
    off: usize,
    line: KBytes,
}

impl LineScan {
    pub(crate) fn new(budget: &Budget) -> Self {
        Self { idx: 0, chunk: 0, off: 0, line: KBytes::new_in(budget) }
    }

    /// Gives the line buffer back (rule R10: `sed` releases its state by hand).
    pub(crate) fn release(&mut self) {
        self.line.clear();
        self.line.shrink_to_fit();
    }

    fn take_line(&mut self, ctx: &CmdCtx<'_>, operand: Option<usize>, newline: bool) -> LineOut {
        let text = core::mem::replace(&mut self.line, KBytes::new_in(ctx.live_budget()));
        LineOut { operand, text, newline }
    }

    pub(crate) fn poll_line(&mut self, ctx: &mut CmdCtx<'_>, inputs: &Inputs) -> Result<LineStep, Fail> {
        loop {
            let Some(inp) = inputs.inputs().get(self.idx) else { return Ok(LineStep::Done) };
            let operand = inp.operand;
            let Some(chunk) = inp.data.chunks().nth(self.chunk) else {
                self.idx = self.idx.saturating_add(1);
                self.chunk = 0;
                self.off = 0;
                if !self.line.is_empty() {
                    return Ok(LineStep::Line(self.take_line(ctx, operand, false)));
                }
                continue;
            };
            if ctx.should_yield() { return Ok(LineStep::Yield) }
            let end = self.off.saturating_add(SCAN_STEP).min(chunk.len());
            let slice = chunk.get(self.off..end).unwrap_or(b"");
            ctx.charge_work((slice.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
            match slice.iter().position(|&b| b == b'\n') {
                Some(p) => {
                    self.line.try_extend_from_slice(slice.get(..p).unwrap_or(b""))?;
                    let next = self.off.saturating_add(p).saturating_add(1);
                    if next < chunk.len() { self.off = next; } else { self.chunk = self.chunk.saturating_add(1); self.off = 0; }
                    return Ok(LineStep::Line(self.take_line(ctx, operand, true)));
                }
                None => {
                    self.line.try_extend_from_slice(slice)?;
                    if end < chunk.len() { self.off = end; } else { self.chunk = self.chunk.saturating_add(1); self.off = 0; }
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn index_lines(data: &KChunks, work: &mut dyn FnMut(u64) -> Result<(), Fail>) -> Result<KVec<LineIx>, Fail> {
    let mut flat = KVec::new_in(data.budget());
    index_into(data, work, &mut flat, 0)?;
    let mut out = KVec::new_in(data.budget());
    for i in 0..ix_count(&flat) {
        if let Some(ix) = ix_at(&flat, i) { out.try_push(ix)?; }
    }
    Ok(out)
}

/// The number of lines in a flat index (three `u64` per line: start, end, had_nl).
pub(crate) fn ix_count(flat: &KVec<u64>) -> usize { flat.len() / 3 }

/// Line `i` of a flat index built by `index_into`.
pub(crate) fn ix_at(flat: &KVec<u64>, i: usize) -> Option<LineIx> {
    let at = i.saturating_mul(3);
    match (flat.get(at), flat.get(at.saturating_add(1)), flat.get(at.saturating_add(2))) {
        (Some(&start), Some(&end), Some(&nl)) => Some(LineIx { start, end, had_nl: nl != 0 }),
        _ => None,
    }
}

/// `index_lines` into a caller-owned flat buffer (cleared first), offset by
/// `base`: the form the three commands use, so the frame holds plain `u64`
/// triples and pays no per-type vector drop for the index.
pub(crate) fn index_into(data: &KChunks, work: &mut dyn FnMut(u64) -> Result<(), Fail>, out: &mut KVec<u64>, base: u64) -> Result<(), Fail> {
    out.clear();
    let (mut start, mut at) = (0u64, 0u64);
    for chunk in data.chunks() {
        work((chunk.len() as u64).div_ceil(256))?;
        let mut i = 0usize;
        while let Some(rel) = chunk.get(i..).map_or(None, |s| s.iter().position(|&b| b == b'\n')) {
            let nl = at.saturating_add((i.saturating_add(rel)) as u64);
            out.try_push(base.saturating_add(start))?;
            out.try_push(base.saturating_add(nl))?;
            out.try_push(1)?;
            start = nl.saturating_add(1);
            i = i.saturating_add(rel).saturating_add(1);
        }
        at = at.saturating_add(chunk.len() as u64);
    }
    if start < data.len() {
        out.try_push(base.saturating_add(start))?;
        out.try_push(base.saturating_add(data.len()))?;
        out.try_push(0)?;
    }
    Ok(())
}



/// Copies the `[start, end)` range of `data` into `buf` (grown on `data`'s budget), clearing it first.
pub(crate) fn line_bytes(data: &KChunks, ix: &LineIx, buf: &mut KVec<u8>) -> MemResult<()> {
    buf.clear();
    let mut pos = ix.start;
    let mut tmp = [0u8; BYTE_CHUNK];
    while pos < ix.end {
        let want = ix.end.saturating_sub(pos).min(BYTE_CHUNK as u64) as usize;
        let n = data.read_at(pos, tmp.get_mut(..want).unwrap_or(&mut []));
        if n == 0 { break; }
        buf.try_extend_from_slice(tmp.get(..n).unwrap_or(b""))?;
        pos = pos.saturating_add(n as u64);
    }
    Ok(())
}

/// Spec L9b-1 section 5.6: `true` when the whole input is valid UTF-8 (one leading U+FEFF is
/// reported separately by callers that care, as `cut` does through `Utf8Scan::finish`).
pub(crate) fn is_text(data: &KChunks, work: &mut dyn FnMut(u64) -> Result<(), Fail>) -> Result<bool, Fail> {
    let mut scan = Utf8Scan::new();
    for chunk in data.chunks() {
        work((chunk.len() as u64).div_ceil(256))?;
        scan.step(chunk);
    }
    Ok(scan.finish(data.len()).0)
}

pub(crate) const K_UNIQ: u8 = 0;
pub(crate) const K_TAC: u8 = 1;
pub(crate) const K_REV: u8 = 2;
pub(crate) const K_NL: u8 = 3;
pub(crate) const K_PASTE: u8 = 4;

/// The resumable frame of the S3 filters: the shared slice frame, with
/// its field groups filled only by the command that reads them. `paste`
/// acquires through `inputs` like the others, but cancels all output when
/// any operand failed (section 5.17.2).
pub(crate) type LineFrame = super::slice::SliceFrame;
pub(crate) use super::slice::line_frame;

impl super::slice::SliceFrame {

    /// Indexes input `idx` once and caches it in `lines` across yields.
    pub(crate) fn ensure_lines(&mut self, ctx: &mut CmdCtx<'_>, idx: usize) -> Result<bool, Fail> {
        match self.inputs.inputs().get(idx) {
            None => Ok(false),
            Some(inp) => {
                if self.lines_for != idx {
                    index_into(&inp.data, &mut |u| ctx.charge_work(u), &mut self.lines, 0)?;
                    self.lines_for = idx;
                }
                Ok(true)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::Budget;

    fn budget() -> Result<Budget, &'static str> {
        Budget::root(crate::mem::LimitId(30), u64::MAX).map_err(|_| "budget")
    }

    fn sample(bytes: &[u8]) -> Result<KChunks, &'static str> {
        let b = budget()?;
        let mut c = KChunks::new_in(&b);
        c.try_append(bytes).map_err(|_| "append")?;
        Ok(c)
    }

    #[test]
    fn index_shapes() -> Result<(), &'static str> {
        let mut work = |_: u64| Ok(());
        let mut want = |d: &[u8], w: &[LineIx]| -> Result<(), &'static str> {
            let got = index_lines(&sample(d)?, &mut work).map_err(|_| "index failed")?;
            if got.as_slice() == w { Ok(()) } else { Err("index mismatch") }
        };
        want(b"", &[])?;
        want(b"\n", &[LineIx { start: 0, end: 0, had_nl: true }])?;
        want(b"a\nb", &[LineIx { start: 0, end: 1, had_nl: true }, LineIx { start: 2, end: 3, had_nl: false }])?;
        want(b"a\n", &[LineIx { start: 0, end: 1, had_nl: true }])?;
        want(b"\n\n", &[LineIx { start: 0, end: 0, had_nl: true }, LineIx { start: 1, end: 1, had_nl: true }])?;
        Ok(())
    }

    #[test]
    fn suspended_frame_drop_releases_its_buffers() -> Result<(), &'static str> {
        use crate::cmd::{dyn_frame, CmdCtx};
        use crate::mem::KBox;
        let mut f = super::super::tests::setup_fiber(None, 0, &[], |_| {});
        let budget = f.live_budget().clone();
        let before = budget.used();
        let ctx = CmdCtx { fiber: &mut f, xpg_echo: false };
        let inputs = Inputs::new(&ctx, "uniq", KVec::new_in(ctx.live_budget()), crate::cmd::support::Dash::Stdin).map_err(|_| "inputs")?;
        let mut frame = line_frame(K_UNIQ, inputs, ctx.live_budget());
        frame.out_buf.try_append(b"0123456789abcdef").map_err(|_| "append")?;
        frame.lines.try_push(7u64).map_err(|_| "push")?;
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e).map_err(|_| "box")?;
        let suspended = dyn_frame(boxed);
        if budget.used() <= before { return Err("frame holds no budget"); }
        drop(suspended);
        if budget.used() != before { return Err("suspended frame leak"); }
        Ok(())
    }

    #[test]
    fn bytes_and_text() -> Result<(), &'static str> {
        let mut work = |_: u64| Ok(());
        let b = budget()?;
        let mut buf = KVec::new_in(&b);
        let data = sample("héllo\nxy".as_bytes())?;
        let ix = index_lines(&data, &mut work).map_err(|_| "index failed")?;
        let first = ix.as_slice().first().ok_or("no lines")?;
        line_bytes(&data, first, &mut buf).map_err(|_| "copy failed")?;
        if buf.as_slice() != "héllo".as_bytes() { return Err("line bytes mismatch"); }
        if !is_text(&data, &mut work).map_err(|_| "text failed")? { return Err("want text"); }
        if is_text(&sample(&[0xff, b'a'])?, &mut work).map_err(|_| "text failed")? { return Err("want bytes"); }
        Ok(())
    }
}
