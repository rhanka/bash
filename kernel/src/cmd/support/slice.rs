//! Resumable execution, cap checks, and framed output for `head` and `tail` (spec L9b-1 §5.3, §5.7).
use super::super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll};
use super::lines::LineScan;
use super::slice_opts::{parse_slice_opts, HeaderMode, SliceMode};
use super::slice_scan::{poll_range, RangeScan};
use super::{help, limit, wants_help, Count, Dash, Inputs};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::{Budget, KBox, KBytes, KChunks, KVec};

pub(crate) enum LeafPhase { Acquire, Collect, Process, Merge, Emit, Flush, Compute, Write { idx: usize, hdr_pos: usize, data_pos: u64 } }

type Phase = LeafPhase;

pub(crate) enum LeafKind { Head, Comm, Expand, Unexpand, Fold, Column, Join }

pub(crate) struct SliceFrame {
    pub kind: LeafKind,
    cmd: &'static str, head: bool, mode: SliceMode, count: Count, show_headers: bool,
    pub inputs: Inputs, range_starts: KVec<u64>, range_ends: KVec<u64>, scan: RangeScan, pub phase: Phase,
    pub lines: LineScan,
    pub out_buf: KChunks, pub written: u64,
    pub sep: Option<KBytes>, pub out_sep: Option<KBytes>,
    pub width: u64, pub table: bool, pub no_merge: bool,
    pub breaks: bool, pub bytes_mode: bool, pub initial: bool, pub all: bool,
    pub stops: KVec<u64>,
    pub text_lines: KVec<KBytes>, pub cur: KBytes, pub cur_open: bool,
    pub suppress: [bool; 3], pub left: KVec<KBytes>, pub right: KVec<KBytes>,
    pub f1: u64, pub f2: u64, pub ignore: bool, pub a_flag: [bool; 2], pub v_flag: [bool; 2],
    pub e_str: Option<KBytes>, pub format: KVec<KBytes>,
    pub left_all: KVec<KBytes>, pub left_start: KVec<usize>, pub left_count: KVec<usize>, pub left_keys: KVec<KBytes>,
    pub right_all: KVec<KBytes>, pub right_start: KVec<usize>, pub right_count: KVec<usize>, pub right_keys: KVec<KBytes>,
    pub matched: KVec<bool>, pub mi: usize, pub mj: usize,
}

pub(crate) fn leaf_frame(kind: LeafKind, inputs: Inputs, budget: &Budget) -> SliceFrame {
    SliceFrame {
        kind, cmd: "", head: false, mode: SliceMode::Lines, count: Count { value: 0, from_start: false }, show_headers: false,
        inputs, range_starts: KVec::new_in(budget), range_ends: KVec::new_in(budget), scan: RangeScan::default(), phase: LeafPhase::Acquire,
        lines: LineScan::new(budget),
        out_buf: KChunks::new_in(budget), written: 0,
        sep: None, out_sep: None,
        width: 80, table: false, no_merge: false,
        breaks: false, bytes_mode: false, initial: false, all: false,
        stops: KVec::new_in(budget),
        text_lines: KVec::new_in(budget), cur: KBytes::new_in(budget), cur_open: false,
        suppress: [false; 3], left: KVec::new_in(budget), right: KVec::new_in(budget),
        f1: 1, f2: 1, ignore: false, a_flag: [false; 2], v_flag: [false; 2],
        e_str: None, format: KVec::new_in(budget),
        left_all: KVec::new_in(budget), left_start: KVec::new_in(budget), left_count: KVec::new_in(budget), left_keys: KVec::new_in(budget),
        right_all: KVec::new_in(budget), right_start: KVec::new_in(budget), right_count: KVec::new_in(budget), right_keys: KVec::new_in(budget),
        matched: KVec::new_in(budget), mi: 0, mj: 0,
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
            data_pos = self.range_starts.get(idx).copied().unwrap_or(0);
        }
        self.inputs.write_failures(ctx)?;
        Ok(CmdPoll::Done(i32::from(self.inputs.any_failed())))
    }
}

impl SliceFrame {
    fn resume_slice(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if matches!(self.phase, Phase::Acquire) {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            self.phase = Phase::Compute;
        }
        if matches!(self.phase, Phase::Compute) {
            while self.range_starts.len() < self.inputs.inputs().len() {
                let idx = self.range_starts.len();
                let Some(inp) = self.inputs.inputs().get(idx) else { break; };
                match poll_range(ctx, &inp.data, self.head, self.mode, self.count, &mut self.scan)? {
                    Some(range) => { self.range_starts.try_push(range.0)?; self.range_ends.try_push(range.1)?; self.scan = RangeScan::default(); }
                    None => return Ok(CmdPoll::Yield),
                }
            }
            self.prepare_output(ctx)?;
            let init_pos = self.range_starts.first().copied().unwrap_or(0);
            self.phase = Phase::Write { idx: 0, hdr_pos: 0, data_pos: init_pos };
        }
        if let Phase::Write { idx, hdr_pos, data_pos } = self.phase {
            return self.write_step(ctx, idx, hdr_pos, data_pos);
        }
        Ok(CmdPoll::Done(0))
    }
}

impl CmdFrame for SliceFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        match self.kind {
            LeafKind::Head => self.resume_slice(ctx, outcome),
            LeafKind::Comm => self.resume_comm(ctx, outcome),
            LeafKind::Expand => self.resume_expand(ctx, outcome),
            LeafKind::Unexpand => self.resume_unexpand(ctx, outcome),
            LeafKind::Fold => self.resume_fold(ctx, outcome),
            LeafKind::Column => self.resume_column(ctx, outcome),
            LeafKind::Join => self.resume_join(ctx, outcome),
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
    let mut frame = leaf_frame(LeafKind::Head, inputs, ctx.live_budget());
    frame.cmd = cmd;
    frame.head = head;
    frame.mode = opts.mode;
    frame.count = opts.count;
    frame.show_headers = show_headers;
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}
