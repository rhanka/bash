//! Resumable execution, cap checks, and framed output for `head` and `tail` (spec L9b-1 §5.3, §5.7),
//! plus the folded state of the L9b S3 line filters (one drop glue for every frame).
use super::super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, VfsAccess};
use super::lines::{K_NL, K_PASTE, K_REV, K_TAC, K_UNIQ};
use super::slice_opts::{parse_slice_opts, HeaderMode, SliceMode};
use super::slice_scan::{poll_range, RangeScan};
use super::{help, limit, wants_help, Count, Dash, Inputs};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::{Budget, KBox, KBytes, KChunks, KVec};

enum Phase { Acquire, Compute, Write { idx: usize, hdr_pos: usize, data_pos: u64 } }

pub(crate) const K_SLICE: u8 = 255;

/// The one frame type of `head`/`tail` and the five S3 line filters. `sphase`
/// drives `head`/`tail`; `phase` (a small integer) drives the line filters,
/// whose groups of fields are filled only by the command that owns them.
pub(crate) struct SliceFrame {
    pub(crate) cmd: &'static str, pub(crate) head: bool, pub(crate) mode: SliceMode, pub(crate) slice_count: Count, pub(crate) show_headers: bool,
    pub(crate) inputs: Inputs, pub(crate) range_starts: KVec<u64>, pub(crate) range_ends: KVec<u64>, pub(crate) scan: RangeScan, pub(crate) sphase: Phase,
    pub(crate) lkind: u8, pub(crate) phase: u8, pub(crate) idx: usize, pub(crate) li: usize,
    pub(crate) lines: KVec<u64>, pub(crate) lines_for: usize,
    pub(crate) out_buf: KChunks, pub(crate) written: u64,
    pub(crate) line: KVec<u8>, pub(crate) rev: usize, pub(crate) text: bool,
    pub(crate) starts: KVec<usize>,
    pub(crate) run_len: u64, pub(crate) count: bool, pub(crate) repeated: bool, pub(crate) unique: bool, pub(crate) fold: bool,
    pub(crate) run_first: KVec<u8>, pub(crate) cur: KVec<u8>,
    pub(crate) output: Option<KBytes>, pub(crate) write: Option<VfsAccess>, pub(crate) write_failed: bool,
    pub(crate) style: u8, pub(crate) fmt: u8, pub(crate) width: u64, pub(crate) sep: KBytes,
    pub(crate) num: f64, pub(crate) incr: f64,
    pub(crate) operands: KVec<KBytes>, pub(crate) delims: KVec<KBytes>,
    pub(crate) serial: bool, pub(crate) cursor: usize,
    pub(crate) in_flight: Option<VfsAccess>, pub(crate) aggregate: u64,
    pub(crate) blob: KChunks,
    pub(crate) src_stdin: KVec<u8>, pub(crate) failed: KVec<usize>,
    pub(crate) stdin_data: Option<KChunks>,
    pub(crate) stdin_lines: KVec<u64>, pub(crate) scratch: KVec<u64>,
    pub(crate) stdin_cursor: usize,
    pub(crate) line_off: KVec<u32>, pub(crate) row: usize, pub(crate) sidx: usize,
}

/// A frame of the given line kind (`K_SLICE` for `head`/`tail`), all state empty.
pub(crate) fn line_frame(kind: u8, inputs: Inputs, b: &Budget) -> SliceFrame {
    SliceFrame {
        cmd: "", head: false, mode: SliceMode::Lines, slice_count: Count { value: 0, from_start: false }, show_headers: false,
        inputs, range_starts: KVec::new_in(b), range_ends: KVec::new_in(b), scan: RangeScan::default(), sphase: Phase::Acquire,
        lkind: kind, phase: 0, idx: 0, li: 0,
        lines: KVec::new_in(b), lines_for: usize::MAX,
        out_buf: KChunks::new_in(b), written: 0,
        line: KVec::new_in(b), rev: 0, text: false,
        starts: KVec::new_in(b),
        run_len: 0, count: false, repeated: false, unique: false, fold: false,
        run_first: KVec::new_in(b), cur: KVec::new_in(b),
        output: None, write: None, write_failed: false,
        style: b't', fmt: b'r', width: 6, sep: KBytes::new_in(b),
        num: 1.0, incr: 1.0,
        operands: KVec::new_in(b), delims: KVec::new_in(b),
        serial: false, cursor: 0,
        in_flight: None, aggregate: 0,
        blob: KChunks::new_in(b),
        src_stdin: KVec::new_in(b), failed: KVec::new_in(b),
        stdin_data: None,
        stdin_lines: KVec::new_in(b), scratch: KVec::new_in(b),
        stdin_cursor: 0,
        line_off: KVec::new_in(b), row: 0, sidx: 0,
    }
}

fn copy_seg(dst: &mut [u8], filled: &mut usize, seg: &[u8], seg_start: usize, pos: usize) {
    let cur = pos.saturating_add(*filled);
    let Some(off) = cur.checked_sub(seg_start) else { return; };
    let Some(src) = seg.get(off..) else { return; };
    let Some(out) = dst.get_mut(*filled..) else { return; };
    let mut take = 0usize;
    for (d, s) in out.iter_mut().zip(src.iter()) { *d = *s; take = take.saturating_add(1); }
    *filled = filled.saturating_add(take);
}

impl SliceFrame {
    fn prepare_output(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let mut total: u64 = 0;
        for (i, ((inp, &start), &end)) in self.inputs.inputs().iter().zip(self.range_starts.iter()).zip(self.range_ends.iter()).enumerate() {
            if self.show_headers {
                let op_len = inp.operand.and_then(|oi| self.inputs.operands().get(oi)).map_or(0, KBytes::len) as u64;
                total = total.checked_add(op_len.checked_add(9 + u64::from(i > 0)).ok_or(Fail::Output)?).ok_or(Fail::Output)?;
            }
            total = total.checked_add(end.saturating_sub(start)).ok_or(Fail::Output)?;
        }
        if !self.inputs.operands().is_empty() {
            let (max_out, max_str) = (ctx.limits().vals[I_OUTPUT_SIZE], ctx.limits().vals[I_STRING_LENGTH]);
            let (cap, lim) = if max_out <= max_str { (max_out, "maxOutputSize") } else { (max_str, "maxStringLength") };
            if total > cap { return Err(limit(ctx, self.cmd, "output size", cap, true, lim)); }
        }
        if !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }
        let write_work = total.div_ceil(BYTE_CHUNK as u64).saturating_add(
            if self.show_headers { self.inputs.inputs().len() as u64 } else { 0 },
        );
        if write_work > 0 { ctx.charge_work(write_work)?; }
        Ok(())
    }

    fn write_step(&mut self, ctx: &mut CmdCtx<'_>, mut idx: usize, mut hdr_pos: usize, mut data_pos: u64) -> Result<CmdPoll, Fail> {
        let mut buf = [0u8; BYTE_CHUNK];
        while idx < self.inputs.inputs().len() {
            let Some(inp) = self.inputs.inputs().get(idx) else { break; };
            let (Some(&start), Some(&end)) = (self.range_starts.get(idx), self.range_ends.get(idx)) else { break; };
            if self.show_headers {
                let op = inp.operand.and_then(|oi| self.inputs.operands().get(oi)).map_or(b"".as_slice(), KBytes::as_slice);
                let (prefix, suffix): (&[u8], &[u8]) = (if idx > 0 { b"\n==> " } else { b"==> " }, b" <==\n");
                let hdr_len = prefix.len().saturating_add(op.len()).saturating_add(suffix.len());
                while hdr_pos < hdr_len {
                    if ctx.should_yield() { self.sphase = Phase::Write { idx, hdr_pos, data_pos }; return Ok(CmdPoll::Yield); }
                    let mut filled = 0usize;
                    copy_seg(&mut buf, &mut filled, prefix, 0, hdr_pos);
                    copy_seg(&mut buf, &mut filled, op, prefix.len(), hdr_pos);
                    copy_seg(&mut buf, &mut filled, suffix, prefix.len().saturating_add(op.len()), hdr_pos);
                    if filled == 0 { break; }
                    if let Some(out) = buf.get(..filled) { ctx.stdout(out)?; }
                    hdr_pos = hdr_pos.saturating_add(filled);
                }
            }
            if data_pos < start { data_pos = start; }
            while data_pos < end {
                if ctx.should_yield() { self.sphase = Phase::Write { idx, hdr_pos, data_pos }; return Ok(CmdPoll::Yield); }
                let want = end.saturating_sub(data_pos).min(BYTE_CHUNK as u64) as usize;
                let got = inp.data.read_at(data_pos, buf.get_mut(..want).unwrap_or(&mut []));
                if got == 0 { break; }
                if let Some(out) = buf.get(..got) { ctx.stdout(out)?; }
                data_pos = data_pos.saturating_add(got as u64);
            }
            idx = idx.saturating_add(1);
            hdr_pos = 0;
            data_pos = self.range_starts.get(idx).copied().unwrap_or(0);
        }
        self.inputs.write_failures(ctx)?;
        Ok(CmdPoll::Done(i32::from(self.inputs.any_failed())))
    }
}

impl SliceFrame {
    fn resume_slice(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if matches!(self.sphase, Phase::Acquire) {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            self.sphase = Phase::Compute;
        }
        if matches!(self.sphase, Phase::Compute) {
            while self.range_starts.len() < self.inputs.inputs().len() {
                let idx = self.range_starts.len();
                let Some(inp) = self.inputs.inputs().get(idx) else { break; };
                match poll_range(ctx, &inp.data, self.head, self.mode, self.slice_count, &mut self.scan)? {
                    Some(range) => { self.range_starts.try_push(range.0)?; self.range_ends.try_push(range.1)?; self.scan = RangeScan::default(); }
                    None => return Ok(CmdPoll::Yield),
                }
            }
            self.prepare_output(ctx)?;
            let init_pos = self.range_starts.first().copied().unwrap_or(0);
            self.sphase = Phase::Write { idx: 0, hdr_pos: 0, data_pos: init_pos };
        }
        if let Phase::Write { idx, hdr_pos, data_pos } = self.sphase {
            return self.write_step(ctx, idx, hdr_pos, data_pos);
        }
        Ok(CmdPoll::Done(0))
    }
}

impl CmdFrame for SliceFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        match self.lkind {
            K_UNIQ => super::super::cmd_uniq::resume(self, ctx, outcome),
            K_TAC => super::super::cmd_tac::resume(self, ctx, outcome),
            K_REV => super::super::cmd_rev::resume(self, ctx, outcome),
            K_NL => super::super::cmd_nl::resume(self, ctx, outcome),
            K_PASTE => super::super::cmd_paste::resume(self, ctx, outcome),
            _ => self.resume_slice(ctx, outcome),
        }
    }
}

/// Entry point shared by `head` (`head = true`) and `tail` (`head = false`).
#[inline(never)]
pub(crate) fn run_slice(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>, cmd: &'static str, head: bool, help_text: &'static str) -> Result<CmdPoll, Fail> {
    if wants_help(&args) { return help(ctx, help_text); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let opts = match parse_slice_opts(ctx, cmd, args, !head)? { Ok(p) => p, Err(poll) => return Ok(poll) };
    let show_headers = !opts.operands.is_empty()
        && (opts.headers == HeaderMode::Always || (opts.headers == HeaderMode::Auto && opts.operands.len() >= 2));
    let inputs = Inputs::new(ctx, cmd, opts.operands, Dash::Path)?;
    let mut frame = line_frame(K_SLICE, inputs, ctx.live_budget());
    frame.cmd = cmd;
    frame.head = head;
    frame.mode = opts.mode;
    frame.slice_count = opts.count;
    frame.show_headers = show_headers;
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}
