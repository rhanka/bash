//! Resumable execution, cap checks, and framed output for `head` and `tail` (spec L9b-1 §5.3, §5.7),
//! plus the folded state of the L9b S3 line filters (one drop glue for every frame).
use super::super::{dyn_frame, finish_frame, CmdCtx, CmdFrame, CmdPoll, VfsAccess};
use super::lines::{LineScan, K_NL, K_PASTE, K_REV, K_TAC, K_UNIQ};
use super::slice_opts::{parse_slice_opts, HeaderMode, SliceMode};
use super::slice_scan::{poll_range, RangeScan};
use super::{check_out_cap, help, wants_help, Count, Dash, Inputs};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::Kind;
use crate::mem::{Budget, KBox, KBytes, KChunks, KVec};

pub(crate) enum LeafPhase { Acquire, Collect, Process, Merge, Emit, Flush, Compute, Write { idx: usize, hdr_pos: usize, data_pos: u64 } }

type Phase = LeafPhase;

#[repr(u8)]
pub(crate) enum LeafKind { Comm = 5, Expand, Unexpand, Fold, Column, Join }

const K_CP: u8 = 254;
pub(crate) const K_SLICE: u8 = 255;

/// The one frame type of `head`/`tail` and the three S3 line filters. `sphase`
/// drives `head`/`tail`; `phase` (a small integer) drives the line filters,
/// whose groups of fields are filled only by the command that owns them.
/// `paste` reuses `idx` (build cursor, then serial index), `li` (parallel
/// row), `rev` and `lines_for` (stdin queue segment bounds in `lines`),
/// `text` (its serial flag), `range_starts` (per-source line offsets) and
/// `range_ends` (index scratch); its own field is `delims` below `starts`.
pub(crate) struct SliceFrame {
    pub(crate) cmd: &'static str, pub(crate) head: bool, pub(crate) mode: SliceMode, pub(crate) slice_count: Count, pub(crate) show_headers: bool,
    pub(crate) inputs: Inputs, pub(crate) range_starts: KVec<u64>, pub(crate) range_ends: KVec<u64>, pub(crate) scan: RangeScan, pub(crate) sphase: Phase,
    pub(crate) lkind: u8, pub(crate) phase: u8, pub(crate) idx: usize, pub(crate) li: usize,
    pub(crate) lines: KVec<u64>, pub(crate) lines_for: usize,
    pub(crate) out_buf: KChunks, pub(crate) written: u64,
    pub(crate) line: KVec<u8>, pub(crate) rev: usize, pub(crate) text: bool,
    pub(crate) starts: KVec<usize>,
    pub(crate) style: u8, pub(crate) fmt: u8, pub(crate) width: u64, pub(crate) sep: KBytes,
    pub(crate) num: f64, pub(crate) incr: f64,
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
    pub(crate) run_len: u64, pub(crate) count: bool, pub(crate) repeated: bool, pub(crate) unique: bool, pub(crate) fold: bool,
    pub(crate) run_first: KVec<u8>,
    pub(crate) output: Option<KBytes>, pub(crate) write: Option<VfsAccess>, pub(crate) write_failed: bool,
    pub(crate) delims: KVec<KBytes>,
    pub leaf_lines: LineScan,
    pub leaf_sep: Option<KBytes>, pub out_sep: Option<KBytes>,
    pub table: bool, pub no_merge: bool,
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
        style: b't', fmt: b'r', width: 6, sep: KBytes::new_in(b),
        num: 1.0, incr: 1.0,
        flags: 0, cphase: 0, failed: false, dest_is_dir: false,
        src_kind: Kind::File, cur_dest: KBytes::new_in(b), dst_real: None,
        out: KVec::new_in(b), err: KVec::new_in(b), fpos: 0, fchecked: false,
        run_len: 0, count: false, repeated: false, unique: false, fold: false,
        run_first: KVec::new_in(b),
        output: None, write: None, write_failed: false,
        delims: KVec::new_in(b),
        leaf_lines: LineScan::new(b),
        leaf_sep: None, out_sep: None,
        table: false, no_merge: false,
        breaks: false, bytes_mode: false, initial: false, all: false,
        stops: KVec::new_in(b),
        text_lines: KVec::new_in(b), cur: KBytes::new_in(b), cur_open: false,
        suppress: [false; 3], left: KVec::new_in(b), right: KVec::new_in(b),
        f1: 1, f2: 1, ignore: false, a_flag: [false; 2], v_flag: [false; 2],
        e_str: None, format: KVec::new_in(b),
        left_all: KVec::new_in(b), left_start: KVec::new_in(b), left_count: KVec::new_in(b), left_keys: KVec::new_in(b),
        right_all: KVec::new_in(b), right_start: KVec::new_in(b), right_count: KVec::new_in(b), right_keys: KVec::new_in(b),
        matched: KVec::new_in(b), mi: 0, mj: 0,
    }
}

pub(crate) fn leaf_frame(kind: LeafKind, inputs: Inputs, budget: &Budget) -> SliceFrame {
    let mut frame = line_frame(kind as u8, inputs, budget);
    frame.width = 80;
    frame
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
        for (i, ((inp, &start), &end)) in self.inputs.inputs().iter().zip(self.range_starts.iter()).zip(self.range_ends.iter()).enumerate() {
            if self.show_headers {
                let op_len = inp.operand.and_then(|oi| self.inputs.operands().get(oi)).map_or(0, KBytes::len) as u64;
                total = total.checked_add(op_len.checked_add(9 + u64::from(i > 0)).ok_or(Fail::Output)?).ok_or(Fail::Output)?;
            }
            total = total.checked_add(end.saturating_sub(start)).ok_or(Fail::Output)?;
        }
        if self.inputs.operands().is_empty() {
            if !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }
        } else {
            check_out_cap(ctx, self.cmd, total)?;
        }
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
            K_CP => self.run_once(ctx, outcome),
            K_UNIQ => super::super::cmd_uniq::resume(self, ctx, outcome),
            K_TAC => super::super::cmd_tac::resume(self, ctx, outcome),
            K_REV => super::super::cmd_rev::resume(self, ctx, outcome),
            K_NL => super::super::cmd_nl::resume(self, ctx, outcome),
            K_PASTE => super::super::cmd_paste::resume(self, ctx, outcome),
            kind if kind == LeafKind::Comm as u8 => self.resume_comm(ctx, outcome),
            kind if kind == LeafKind::Expand as u8 => self.resume_expand(ctx, outcome),
            kind if kind == LeafKind::Unexpand as u8 => self.resume_unexpand(ctx, outcome),
            kind if kind == LeafKind::Fold as u8 => self.resume_fold(ctx, outcome),
            kind if kind == LeafKind::Column as u8 => self.resume_column(ctx, outcome),
            kind if kind == LeafKind::Join as u8 => self.resume_join(ctx, outcome),
            _ => self.resume_slice(ctx, outcome),
        }
    }
}

/// Entry point shared by `head` (`head = true`) and `tail` (`head = false`).
#[inline(never)]
pub(crate) fn cp_frame(ctx: &mut CmdCtx<'_>, cmd: &'static str, flags: u8, operands: KVec<KBytes>, dest_is_dir: bool, cphase: u8, format: Option<KBytes>) -> Result<SliceFrame, Fail> {
    let inputs = Inputs::new(ctx, cmd, operands, Dash::Path)?;
    let mut frame = line_frame(K_CP, inputs, ctx.live_budget());
    frame.cmd = cmd;
    frame.flags = flags;
    frame.dest_is_dir = dest_is_dir;
    frame.cphase = cphase;
    frame.dst_real = format;
    Ok(frame)
}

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
    finish_frame(ctx, frame)
}
