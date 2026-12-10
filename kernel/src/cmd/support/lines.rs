//! One line index for the whole-input filters of spec L9b section 4.2 (slice S3):
//! `uniq`, `tac`, `rev`, `nl` and `paste` agree byte for byte on what a line is.
//! The five commands also share one resumable frame type (`LineFrame`), so the
//! slice pays one frame instantiation instead of five.
use super::super::{CmdCtx, CmdFrame, CmdPoll, Outcome, VfsAccess};
use super::utf8::Utf8Scan;
use super::Inputs;
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::mem::{Budget, KBytes, KChunks, KVec, MemResult};
use core::mem::ManuallyDrop;

/// A line is the half-open byte range `[start, end)` of the input without its `\n`; `had_nl` keeps
/// whether that `\n` was present. An empty input has no line; a final `\n` does not add a line.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct LineIx { pub start: u64, pub end: u64, pub had_nl: bool }

/// Indexes every line of `data`, charging one work unit per 256 bytes scanned through `work`.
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
/// `base`: the form the five commands use, so the frame holds plain `u64`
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

/// The one resumable frame of the five S3 filters. Fields are grouped by the
/// command that reads them; every field starts empty and `start` of each
/// command fills only its own group. `paste` never polls `inputs` (it acquires
/// its operands itself, section 5.17.2); its `Inputs` is inert state.
///
/// Owned fields are `ManuallyDrop` so the frame type itself needs no drop
/// glue (SZ rule r10: the slice must not add a `drop_in_place` function).
/// `drop_fields` runs them exactly once, from `resume` on every terminal
/// result (`Done` or `Err`); the VM never resumes a frame after either. A
/// frame dropped while suspended (instance teardown) leaks its buffers with
/// the instance, like every other frame allocation of that exec.
pub(crate) struct LineFrame {
    pub kind: u8, pub inputs: ManuallyDrop<Inputs>, pub phase: u8, pub idx: usize, pub li: usize,
    pub lines: ManuallyDrop<KVec<u64>>, pub lines_for: usize,
    pub out_buf: ManuallyDrop<KChunks>, pub written: u64,
    pub line: ManuallyDrop<KVec<u8>>, pub rev: usize, pub text: bool,
    pub starts: ManuallyDrop<KVec<usize>>,
    pub run_len: u64, pub count: bool, pub repeated: bool, pub unique: bool, pub fold: bool,
    pub run_first: ManuallyDrop<KVec<u8>>, pub cur: ManuallyDrop<KVec<u8>>,
    pub output: ManuallyDrop<Option<KBytes>>,
    pub write: ManuallyDrop<Option<VfsAccess>>, pub write_failed: bool,
    pub style: u8, pub fmt: u8, pub width: u64, pub sep: ManuallyDrop<KBytes>,
    pub num: f64, pub incr: f64,
    pub operands: ManuallyDrop<KVec<KBytes>>, pub delims: ManuallyDrop<KVec<KBytes>>,
    pub serial: bool, pub cursor: usize,
    pub in_flight: ManuallyDrop<Option<VfsAccess>>, pub aggregate: u64,
    pub blob: ManuallyDrop<KChunks>,
    pub src_stdin: ManuallyDrop<KVec<u8>>, pub failed: ManuallyDrop<KVec<usize>>,
    pub stdin_data: ManuallyDrop<Option<KChunks>>,
    pub stdin_lines: ManuallyDrop<KVec<u64>>, pub scratch: ManuallyDrop<KVec<u64>>,
    pub stdin_cursor: usize,
    pub line_off: ManuallyDrop<KVec<u32>>, pub row: usize, pub sidx: usize,
    pub cleaned: bool,
}

impl LineFrame {
    pub(crate) fn new(kind: u8, inputs: Inputs, b: &Budget) -> Self {
        Self {
            kind, inputs: ManuallyDrop::new(inputs), phase: 0, idx: 0, li: 0,
            lines: ManuallyDrop::new(KVec::new_in(b)), lines_for: usize::MAX,
            out_buf: ManuallyDrop::new(KChunks::new_in(b)), written: 0,
            line: ManuallyDrop::new(KVec::new_in(b)),
            rev: 0, text: false, starts: ManuallyDrop::new(KVec::new_in(b)),
            run_len: 0, count: false, repeated: false, unique: false, fold: false,
            run_first: ManuallyDrop::new(KVec::new_in(b)), cur: ManuallyDrop::new(KVec::new_in(b)),
            output: ManuallyDrop::new(None), write: ManuallyDrop::new(None), write_failed: false,
            style: b't', fmt: b'r', width: 6, sep: ManuallyDrop::new(KBytes::new_in(b)), num: 1.0, incr: 1.0,
            operands: ManuallyDrop::new(KVec::new_in(b)), delims: ManuallyDrop::new(KVec::new_in(b)),
            serial: false, cursor: 0,
            in_flight: ManuallyDrop::new(None), aggregate: 0, blob: ManuallyDrop::new(KChunks::new_in(b)),
            src_stdin: ManuallyDrop::new(KVec::new_in(b)),
            failed: ManuallyDrop::new(KVec::new_in(b)), stdin_data: ManuallyDrop::new(None),
            stdin_lines: ManuallyDrop::new(KVec::new_in(b)), scratch: ManuallyDrop::new(KVec::new_in(b)),
            stdin_cursor: 0,
            line_off: ManuallyDrop::new(KVec::new_in(b)), row: 0, sidx: 0, cleaned: false,
        }
    }

    /// Drops every owned field once. Called on terminal resume results and
    /// by `start` when boxing the frame fails.
    pub(crate) fn drop_fields(&mut self) {
        if self.cleaned { return; }
        self.cleaned = true;
        // SAFETY: `cleaned` starts false, is set before any drop, and every
        // caller drops the frame itself right after (terminal resume, or the
        // boxing failure in `start`), so each field is dropped exactly once
        // and none is read afterwards.
        unsafe {
            ManuallyDrop::drop(&mut self.inputs);
            ManuallyDrop::drop(&mut self.lines);
            ManuallyDrop::drop(&mut self.out_buf);
            ManuallyDrop::drop(&mut self.line);
            ManuallyDrop::drop(&mut self.starts);
            ManuallyDrop::drop(&mut self.run_first);
            ManuallyDrop::drop(&mut self.cur);
            ManuallyDrop::drop(&mut self.output);
            ManuallyDrop::drop(&mut self.write);
            ManuallyDrop::drop(&mut self.sep);
            ManuallyDrop::drop(&mut self.operands);
            ManuallyDrop::drop(&mut self.delims);
            ManuallyDrop::drop(&mut self.in_flight);
            ManuallyDrop::drop(&mut self.blob);
            ManuallyDrop::drop(&mut self.src_stdin);
            ManuallyDrop::drop(&mut self.failed);
            ManuallyDrop::drop(&mut self.stdin_data);
            ManuallyDrop::drop(&mut self.stdin_lines);
            ManuallyDrop::drop(&mut self.scratch);
            ManuallyDrop::drop(&mut self.line_off);
        }
    }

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

impl CmdFrame for LineFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let result = match self.kind {
            K_UNIQ => super::super::cmd_uniq::resume(self, ctx, outcome),
            K_TAC => super::super::cmd_tac::resume(self, ctx, outcome),
            K_REV => super::super::cmd_rev::resume(self, ctx, outcome),
            K_NL => super::super::cmd_nl::resume(self, ctx, outcome),
            _ => super::super::cmd_paste::resume(self, ctx, outcome),
        };
        if !matches!(result, Ok(CmdPoll::Yield | CmdPoll::Host(_))) { self.drop_fields(); }
        result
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
