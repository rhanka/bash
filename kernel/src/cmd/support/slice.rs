//! Resumable execution, cap checks, and framed output for `head` and `tail` (spec L9b-1 §5.3, §5.7).
use super::super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll};
use super::slice_opts::{parse_slice_opts, HeaderMode, SliceMode};
use super::slice_scan::{poll_range, RangeScan};
use super::{help, limit, wants_help, Count, Dash, Inputs};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::Kind;
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::{KBox, KBytes, KVec};

enum Phase { Acquire, Compute, Write { idx: usize, hdr_pos: usize, data_pos: u64 } }

pub(crate) struct SliceFrame {
    pub(crate) cmd: &'static str, head: bool, mode: SliceMode, pub(crate) count: Count, show_headers: bool,
    pub(crate) inputs: Inputs, ranges: KVec<(u64, u64)>, scan: RangeScan, phase: Phase,
    // `cp` state folded in from the former `cmd_cp::Loop` (BR109-EX1): plain fields
    // on this existing frame type, so a suspended `cp` dropped by the fiber releases
    // them without a new `drop_in_place` instantiation (rule r10). The operand index
    // and in-flight access ride `Inputs`, and under `cp` the slice `count` slot holds
    // first the walk entry count, then (`from_start`) the failed traversal limit index.
    pub(crate) flags: u8,
    pub(crate) cphase: u8,
    pub(crate) failed: bool,
    pub(crate) dest_is_dir: bool,
    pub(crate) src_kind: Kind,
    pub(crate) cur_dest: KBytes,
    pub(crate) dst_real: Option<KBytes>,
    pub(crate) out: KVec<u8>,
    pub(crate) err: KVec<u8>,
    // `readlink`/`stat` reuse (BR-s6c-EX1): `cur_dest` holds the canonical path,
    // `dst_real` the visited set (`readlink`) or the format (`stat`), `count.value`
    // the hop count; none of the cp-only fields is touched under another `cmd`.
    // `cp` flush cursor (BR109-EX1 addendum): chunk offset and whole-buffer length
    // check done, so a yield mid-flush resumes the chunked flush without rewriting.
    pub(crate) fpos: usize,
    pub(crate) fchecked: bool,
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
    /// Shared suspend tail (review size saving 1): box the folded frame and suspend
    /// it unless the first resume already finished, paying this code once.
    #[inline(never)]
    pub(crate) fn finish(self, ctx: &mut CmdCtx<'_>, poll: CmdPoll) -> Result<CmdPoll, Fail> {
        if !matches!(poll, CmdPoll::Done(_)) {
            let boxed = KBox::try_new_in(self, ctx.live_budget()).map_err(|(_, e)| e)?;
            ctx.suspend(dyn_frame(boxed));
        }
        Ok(poll)
    }

    fn prepare_output(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let mut total: u64 = 0;
        for (i, (inp, &(start, end))) in self.inputs.inputs().iter().zip(self.ranges.iter()).enumerate() {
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
            let Some(&(start, end)) = self.ranges.get(idx) else { break; };
            if self.show_headers {
                let op = inp.operand.and_then(|oi| self.inputs.operands().get(oi)).map_or(b"".as_slice(), KBytes::as_slice);
                let (prefix, suffix): (&[u8], &[u8]) = (if idx > 0 { b"\n==> " } else { b"==> " }, b" <==\n");
                let hdr_len = prefix.len().saturating_add(op.len()).saturating_add(suffix.len());
                while hdr_pos < hdr_len {
                    if ctx.should_yield() { self.phase = Phase::Write { idx, hdr_pos, data_pos }; return Ok(CmdPoll::Yield); }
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
                if ctx.should_yield() { self.phase = Phase::Write { idx, hdr_pos, data_pos }; return Ok(CmdPoll::Yield); }
                let want = end.saturating_sub(data_pos).min(BYTE_CHUNK as u64) as usize;
                let got = inp.data.read_at(data_pos, buf.get_mut(..want).unwrap_or(&mut []));
                if got == 0 { break; }
                if let Some(out) = buf.get(..got) { ctx.stdout(out)?; }
                data_pos = data_pos.saturating_add(got as u64);
            }
            idx = idx.saturating_add(1);
            hdr_pos = 0;
            data_pos = self.ranges.get(idx).map_or(0, |&(s, _)| s);
        }
        self.inputs.write_failures(ctx)?;
        Ok(CmdPoll::Done(i32::from(self.inputs.any_failed())))
    }
}

impl CmdFrame for SliceFrame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if matches!(self.cmd, "cp" | "readlink" | "stat") { return self.run_once(ctx, outcome); }
        if matches!(self.phase, Phase::Acquire) {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            self.phase = Phase::Compute;
        }
        if matches!(self.phase, Phase::Compute) {
            while self.ranges.len() < self.inputs.inputs().len() {
                let idx = self.ranges.len();
                let Some(inp) = self.inputs.inputs().get(idx) else { break; };
                match poll_range(ctx, &inp.data, self.head, self.mode, self.count, &mut self.scan)? {
                    Some(range) => { self.ranges.try_push(range)?; self.scan = RangeScan::default(); }
                    None => return Ok(CmdPoll::Yield),
                }
            }
            self.prepare_output(ctx)?;
            let init_pos = self.ranges.first().map_or(0, |&(s, _)| s);
            self.phase = Phase::Write { idx: 0, hdr_pos: 0, data_pos: init_pos };
        }
        if let Phase::Write { idx, hdr_pos, data_pos } = self.phase {
            return self.write_step(ctx, idx, hdr_pos, data_pos);
        }
        Ok(CmdPoll::Done(0))
    }
}

/// The folded frame of `cp`, `readlink` and `stat` (BR109-EX1, BR-s6c-EX1): the slice
/// fields stay empty and `phase` never advances. `format` rides `dst_real` under `stat`.
pub(crate) fn cp_frame(ctx: &mut CmdCtx<'_>, cmd: &'static str, flags: u8, operands: KVec<KBytes>, dest_is_dir: bool, cphase: u8, format: Option<KBytes>) -> Result<SliceFrame, Fail> {
    let budget = ctx.live_budget().clone();
    Ok(SliceFrame {
        cmd, head: false, mode: SliceMode::Lines, count: Count { value: 0, from_start: false }, show_headers: false,
        inputs: Inputs::new(ctx, cmd, operands, Dash::Path)?, ranges: KVec::new_in(&budget), scan: RangeScan::default(), phase: Phase::Acquire,
        flags, cphase, failed: false, dest_is_dir, src_kind: Kind::File,
        cur_dest: KBytes::new_in(&budget), dst_real: format, out: KVec::new_in(&budget), err: KVec::new_in(&budget),
        fpos: 0, fchecked: false,
    })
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
    let ranges = KVec::new_in(ctx.live_budget());
    let mut frame = SliceFrame {
        cmd, head, mode: opts.mode, count: opts.count, show_headers, inputs, ranges, scan: RangeScan::default(), phase: Phase::Acquire,
        flags: 0, cphase: 0, failed: false, dest_is_dir: false,
        src_kind: Kind::File, cur_dest: KBytes::new_in(ctx.live_budget()), dst_real: None,
        out: KVec::new_in(ctx.live_budget()), err: KVec::new_in(ctx.live_budget()),
        fpos: 0, fchecked: false,
    };
    let poll = frame.resume(ctx, None)?;
    frame.finish(ctx, poll)
}
