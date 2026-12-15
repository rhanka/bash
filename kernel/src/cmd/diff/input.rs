//! Bounded two-slot input acquisition, line indexing, `-i` key normalization, and aligned comparison for `diff`.
use super::super::support::{
    self,
    lines::{ix_at, ix_count, LineIx},
    utf8::{is_case_ignorable, is_cased},
};
use super::super::{CmdCtx, CmdPoll, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::Code;
use crate::limits::{I_ARRAY_ELEMENTS, I_INPUT_BYTES};
use crate::mem::{headroom, Budget, KBytes, KChunks, KVec, MemError};

pub(crate) const STEP_BYTES: usize = 16_384;
pub(crate) const FNV_OFF: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

#[inline(never)]
pub(crate) fn arr_limit(ctx: &CmdCtx<'_>, what: &str, max: u64) -> Fail {
    support::limit(ctx, "diff", what, max, false, "maxArrayElements")
}

#[inline(never)]
fn in_limit(ctx: &CmdCtx<'_>, max: u64) -> Fail {
    support::limit(ctx, "diff", "aggregate input size", max, true, "maxInputBytes")
}

#[inline(never)]
pub(crate) fn charge_bytes(ctx: &mut CmdCtx<'_>, bytes: usize) -> Result<(), Fail> {
    let u = (bytes as u64).div_ceil(BYTE_CHUNK as u64).max(1);
    ctx.charge_work(u)?;
    ctx.fiber.burn_ticks(u);
    Ok(())
}

pub(crate) fn hash_step(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

/// Acquired operand bytes, flat line index, and optional normalized keys for one `diff` slot.
pub(crate) struct DiffSide {
    pub operand: KBytes,
    pub data: KChunks,
    pub lines: KVec<u64>,
    pub keys: KChunks,
    pub key_ends: KVec<u64>,
    pub hashes: KVec<u64>,
}

impl DiffSide {
    pub(crate) fn new(budget: &Budget, operand: KBytes) -> Self {
        Self {
            operand,
            data: KChunks::new_in(budget),
            lines: KVec::new_in(budget),
            keys: KChunks::new_in(budget),
            key_ends: KVec::new_in(budget),
            hashes: KVec::new_in(budget),
        }
    }

    pub(crate) fn line_count(&self) -> usize { ix_count(&self.lines) }
    pub(crate) fn line_ix(&self, i: usize) -> Option<LineIx> { ix_at(&self.lines, i) }

    pub(crate) fn key_span(&self, i: usize, fold: bool) -> Option<(u64, u64, bool)> {
        let ix = self.line_ix(i)?;
        if !fold { return Some((ix.start, ix.end, ix.had_nl)); }
        let start = if i > 0 { self.key_ends.get(i - 1).copied()? } else { 0 };
        Some((start, self.key_ends.get(i).copied()?, ix.had_nl))
    }

    pub(crate) fn key_chunks(&self, fold: bool) -> &KChunks { if fold { &self.keys } else { &self.data } }

    /// §4.1: the keys are dead once the comparison is decided and the frame renders.
    pub(crate) fn release_keys(&mut self) {
        let idle = headroom();
        self.keys = KChunks::new_in(&idle);
        self.key_ends = KVec::new_in(&idle);
        self.hashes = KVec::new_in(&idle);
    }

    /// §4.1: gives every container back. Clearing capacity is not enough: each container also owns a
    /// cloned `Budget` handle, which outlives the fibre that ran the comparison unless it is dropped.
    /// The replacements are empty and sit on the transfer account, whose node is a static, so the
    /// values they replace free their block, release their charge and drop their handle.
    pub(crate) fn release(&mut self) {
        let idle = headroom();
        self.operand = KBytes::new_in(&idle);
        self.data = KChunks::new_in(&idle);
        self.lines = KVec::new_in(&idle);
        self.release_keys();
    }
}

/// Resumable left-to-right two-operand acquisition using bounded `VfsAccess::read_chunk` reads.
pub(crate) struct DiffAcquire {
    slot: u8,
    aggregate: u64,
    pub same_stdin: bool,
    in_flight: Option<VfsAccess>,
    pub failed: Option<(u8, Code)>,
}

impl DiffAcquire {
    pub(crate) fn new() -> Self {
        Self { slot: 0, aggregate: 0, same_stdin: false, in_flight: None, failed: None }
    }

    pub(crate) fn release(&mut self) { self.in_flight = None; }

    #[inline(never)]
    pub(crate) fn poll(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        sides: &mut [DiffSide; 2],
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        let max_in = ctx.limits().vals[I_INPUT_BYTES];
        let left_dash = sides[0].operand.as_slice() == b"-";
        while let Some(s) = sides.get_mut(self.slot as usize) {
            if self.failed.is_some() { break; }
            if let Some(vfs) = self.in_flight.as_mut() {
                if outcome.is_none() && ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(Some(poll)),
                    VfsPoll::Ready(reply) => {
                        if !matches!(reply, Ok(VfsReply::Chunk(_, false))) { self.in_flight = None; }
                        match reply {
                            Ok(VfsReply::Chunk(chunk, eof)) => {
                                charge_bytes(ctx, chunk.len())?;
                                self.aggregate = self.aggregate.saturating_add(chunk.len() as u64);
                                if !chunk.is_empty() { s.data.try_append(&chunk)?; }
                                if eof { self.slot += 1; }
                            }
                            Ok(_) => self.failed = Some((self.slot, Code::Io)),
                            Err(Code::TooLarge) => return Err(in_limit(ctx, max_in)),
                            Err(Code::NoSpace) => return Err(Fail::Mem(MemError::Ceiling)),
                            Err(code) => self.failed = Some((self.slot, code)),
                        }
                    }
                }
                continue;
            }
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            let op = s.operand.as_slice();
            if op == b"-" {
                if self.slot == 1 && left_dash {
                    self.same_stdin = true;
                    self.slot = 2;
                    break;
                }
                let n = ctx.stdin().len();
                if n > max_in.saturating_sub(self.aggregate) { return Err(in_limit(ctx, max_in)); }
                self.aggregate = self.aggregate.saturating_add(n);
                charge_bytes(ctx, n as usize)?;
                core::mem::swap(ctx.stdin(), &mut s.data);
                self.slot += 1;
            } else if op.is_empty() || op.contains(&0) {
                self.failed = Some((self.slot, Code::NotFound));
            } else {
                let rem = max_in.saturating_sub(self.aggregate);
                self.in_flight = Some(VfsAccess::read_chunk(ctx, op, rem, STEP_BYTES as u32)?);
            }
        }
        Ok(None)
    }

    pub(crate) fn write_failure(&self, ctx: &mut CmdCtx<'_>, sides: &[DiffSide; 2]) -> Result<bool, Fail> {
        let Some((slot, _)) = self.failed else { return Ok(false); };
        let op = sides[slot as usize].operand.as_slice();
        support::write_stderr_parts(ctx, &[b"diff: ", op, b": No such file or directory\n"])?;
        Ok(true)
    }
}

/// Resumable line indexer, `-i` key normalizer, and per-line hash builder.
pub(crate) struct DiffPrep {
    phase: u8,
    side: usize,
    pos: u64,
    line_start: u64,
    line_hash: u64,
    total_lines: u64,
    line_idx: usize,
    preceded_cased: bool,
    pending_sigma: usize,
    /// Bytes of `line_buf` already hashed and published for the line being flushed.
    flush_off: usize,
    line_buf: KBytes,
}

fn push_line(
    ctx: &CmdCtx<'_>, s: &mut DiffSide, total: &mut u64, max_arr: u64,
    start: u64, end: u64, nl: u64, fold: bool, hash: u64,
) -> Result<(), Fail> {
    if *total >= max_arr { return Err(arr_limit(ctx, "line count", max_arr)); }
    s.lines.try_extend_from_slice(&[start, end, nl])?;
    if !fold { s.hashes.try_push(hash)?; }
    *total += 1;
    Ok(())
}

impl DiffPrep {
    pub(crate) fn new(budget: &Budget) -> Self {
        Self {
            phase: 0, side: 0, pos: 0, line_start: 0, line_hash: FNV_OFF, total_lines: 0,
            line_idx: 0, preceded_cased: false, pending_sigma: usize::MAX, flush_off: 0,
            line_buf: KBytes::new_in(budget),
        }
    }

    pub(crate) fn release(&mut self) {
        let idle = headroom();
        self.line_buf = KBytes::new_in(&idle);
    }

    #[inline(never)]
    pub(crate) fn poll(&mut self, ctx: &mut CmdCtx<'_>, sides: &mut [DiffSide; 2], fold: bool) -> Result<bool, Fail> {
        let max_arr = ctx.limits().vals[I_ARRAY_ELEMENTS];
        let mut buf = [0u8; STEP_BYTES];
        if self.phase == 0 {
            while let Some(s) = sides.get_mut(self.side) {
                if ctx.should_yield() { return Ok(false); }
                let n = s.data.read_at(self.pos, &mut buf);
                if n == 0 {
                    if self.line_start < s.data.len() {
                        push_line(ctx, s, &mut self.total_lines, max_arr, self.line_start, s.data.len(), 0, fold, self.line_hash)?;
                    }
                    self.side += 1;
                    self.pos = 0;
                    self.line_start = 0;
                    self.line_hash = FNV_OFF;
                    continue;
                }
                charge_bytes(ctx, n)?;
                let chunk = &buf[..n];
                let mut scan = 0usize;
                while let Some(rel) = chunk[scan..].iter().position(|&b| b == b'\n') {
                    let end = scan + rel;
                    if !fold { self.line_hash = hash_step(self.line_hash, &chunk[scan..end]); }
                    let nl = self.pos + end as u64;
                    push_line(ctx, s, &mut self.total_lines, max_arr, self.line_start, nl, 1, fold, self.line_hash)?;
                    if !fold { self.line_hash = FNV_OFF; }
                    self.line_start = nl + 1;
                    scan = end + 1;
                }
                if !fold && scan < n { self.line_hash = hash_step(self.line_hash, &chunk[scan..]); }
                self.pos += n as u64;
            }
            self.side = 0;
            self.line_idx = 0;
            self.pos = 0;
            self.phase = if fold { 1 } else { 2 };
        }
        if self.phase == 1 {
            let mut ops = 0u16;
            while let Some(s) = sides.get_mut(self.side) {
                let Some(ix) = s.line_ix(self.line_idx) else {
                    self.side += 1;
                    self.line_idx = 0;
                    self.pos = 0;
                    continue;
                };
                if ops >= 256 || ctx.should_yield() { return Ok(false); }
                let len = ix.end.saturating_sub(ix.start);
                let rem = len.saturating_sub(self.pos);
                if rem > 0 {
                    let n = s.data.read_at(ix.start + self.pos, &mut buf[..rem.min(STEP_BYTES as u64) as usize]);
                    let k = if self.pos + (n as u64) < len { complete_utf8_prefix_len(&buf[..n]) } else { n };
                    charge_bytes(ctx, k)?;
                    normalize_slice(&buf[..k], &mut self.line_buf, &mut self.preceded_cased, &mut self.pending_sigma)?;
                    self.pos += k as u64;
                } else if len == 0 {
                    // The empty line is the only end-of-line pass with no key to flush, so it pays its
                    // unit here, once. Every other pass is paid by the windows it reads and hashes;
                    // charging a resume inside the flush as well would make the run's total work depend
                    // on the fuel slice (§4.3).
                    ctx.charge_work(1)?;
                }
                ops += 1;
                if self.pos >= len {
                    if self.flush_off == 0 {
                        resolve_sigma(&mut self.line_buf, &mut self.pending_sigma, false);
                        self.line_hash = FNV_OFF;
                    }
                    // Final key processing is hashed and published in `STEP_BYTES` checkpoints, so a
                    // multi-megabyte line costs work as it goes instead of one uninterrupted pass (§4.3).
                    while self.flush_off < self.line_buf.len() {
                        if ops >= 256 || ctx.should_yield() { return Ok(false); }
                        let end = self.flush_off.saturating_add(STEP_BYTES).min(self.line_buf.len());
                        let piece = self.line_buf.get(self.flush_off..end).unwrap_or(b"");
                        self.line_hash = hash_step(self.line_hash, piece);
                        charge_bytes(ctx, piece.len())?;
                        if !piece.is_empty() { s.keys.try_append(piece)?; }
                        self.flush_off = end;
                        ops += 1;
                    }
                    s.key_ends.try_push(s.keys.len())?;
                    s.hashes.try_push(self.line_hash)?;
                    self.line_buf.clear();
                    self.preceded_cased = false;
                    self.flush_off = 0;
                    self.line_idx += 1;
                    self.pos = 0;
                }
            }
            self.line_buf.shrink_to_fit();
            self.phase = 2;
        }
        Ok(true)
    }
}

fn complete_utf8_prefix_len(s: &[u8]) -> usize {
    let mut back = 0usize;
    while back < 3 && back < s.len() && (s[s.len() - 1 - back] & 0xC0) == 0x80 { back += 1; }
    if back < s.len() {
        let lead = s.len() - 1 - back;
        let need = match s[lead] { 0xC2..=0xDF => 2, 0xE0..=0xEF => 3, 0xF0..=0xF4 => 4, _ => 1 };
        if s.len() - lead < need { return lead; }
    }
    s.len()
}

fn resolve_sigma(out: &mut KBytes, pending: &mut usize, followed_cased: bool) {
    if *pending != usize::MAX {
        if !followed_cased {
            if let Some(slot) = out.get_mut(*pending + 1) { *slot = 0x82; }
        }
        *pending = usize::MAX;
    }
}

fn normalize_slice(slice: &[u8], out: &mut KBytes, preceded_cased: &mut bool, pending_sigma: &mut usize) -> Result<(), Fail> {
    let mut enc = [0u8; 4];
    for chunk in slice.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c == '\u{03A3}' {
                resolve_sigma(out, pending_sigma, true);
                if *preceded_cased { *pending_sigma = out.len(); }
                out.try_extend_from_slice(&[0xCF, 0x83])?;
                *preceded_cased = true;
            } else {
                if !is_case_ignorable(c) {
                    let cased = is_cased(c);
                    resolve_sigma(out, pending_sigma, cased);
                    *preceded_cased = cased;
                }
                for lc in c.to_lowercase() { out.try_extend_from_slice(lc.encode_utf8(&mut enc).as_bytes())?; }
            }
        }
        if !chunk.invalid().is_empty() {
            resolve_sigma(out, pending_sigma, false);
            *preceded_cased = false;
            out.try_extend_from_slice(chunk.invalid())?;
        }
    }
    Ok(())
}

/// Resumable exact byte comparison across two `KChunks` ranges, yielding on fuel.
pub(crate) fn cmp_chunks_step(
    a: &KChunks, a_off: u64, b: &KChunks, b_off: u64, len: u64, pos: &mut u64, ctx: &mut CmdCtx<'_>,
) -> Result<Option<bool>, Fail> {
    let (mut ba, mut bb) = ([0u8; 4096], [0u8; 4096]);
    let mut win = 0usize;
    while *pos < len {
        if win >= STEP_BYTES || ctx.should_yield() { return Ok(None); }
        let want = len.saturating_sub(*pos).min(4096) as usize;
        let na = a.read_at(a_off + *pos, &mut ba[..want]);
        let nb = b.read_at(b_off + *pos, &mut bb[..want]);
        charge_bytes(ctx, na)?;
        if na != nb || ba[..na] != bb[..nb] { return Ok(Some(false)); }
        if na == 0 { break; }
        *pos += na as u64;
        win += na;
    }
    Ok(Some(true))
}

#[inline(never)]
pub(crate) fn lines_eq_step(
    ctx: &mut CmdCtx<'_>, sides: &[DiffSide; 2], fold: bool, x: usize, y: usize, cmp_pos: &mut u64,
) -> Result<Option<bool>, Fail> {
    let (Some((s0, e0, nl0)), Some((s1, e1, nl1))) = (sides[0].key_span(x, fold), sides[1].key_span(y, fold)) else {
        return Ok(Some(false));
    };
    if nl0 != nl1 || e0 - s0 != e1 - s1 || sides[0].hashes.get(x) != sides[1].hashes.get(y) {
        return Ok(Some(false));
    }
    cmp_chunks_step(sides[0].key_chunks(fold), s0, sides[1].key_chunks(fold), s1, e0 - s0, cmp_pos, ctx)
}

/// Aligned streaming equality check (raw bytes without `-i`, normalized lines with `-i`).
pub(crate) struct DiffStreamEq { line: usize, pos: u64 }

impl DiffStreamEq {
    pub(crate) fn new() -> Self { Self { line: 0, pos: 0 } }

    #[inline(never)]
    pub(crate) fn poll(&mut self, ctx: &mut CmdCtx<'_>, sides: &[DiffSide; 2], fold: bool) -> Result<Option<bool>, Fail> {
        if !fold {
            if sides[0].data.len() != sides[1].data.len() { return Ok(Some(false)); }
            return cmp_chunks_step(&sides[0].data, 0, &sides[1].data, 0, sides[0].data.len(), &mut self.pos, ctx);
        }
        let n = sides[0].line_count();
        if n != sides[1].line_count() { return Ok(Some(false)); }
        let mut ops = 0u16;
        while self.line < n {
            if ops >= 256 || ctx.should_yield() { return Ok(None); }
            match lines_eq_step(ctx, sides, true, self.line, self.line, &mut self.pos)? {
                Some(true) => { self.line += 1; self.pos = 0; ops += 1; ctx.charge_work(1)?; }
                other => return Ok(other),
            }
        }
        Ok(Some(true))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use super::super::super::{dyn_frame, CmdFrame};
    use crate::fiber::{Fiber, HostReq, Opts, Status, Step};
    use crate::fs::{BatchList, BatchOk, BatchOp, BatchResult, Op, Vfs};
    use crate::mem::{Budget, KBox, KRc, LimitId};
    use crate::shell::{Config, Shell, G_HOST_FS};
    use crate::util::bytes_in;
    use std::{cell::RefCell, format, rc::Rc, string::String, vec::Vec};

    pub(crate) type TRes = Result<(), String>;
    pub(crate) fn chk(ok: bool, msg: &str) -> TRes { if ok { Ok(()) } else { Err(msg.into()) } }

    pub(crate) fn fiber_with(grants: u8, ov: &[(&str, u64)], setup: impl FnOnce(&Vfs) -> Result<(), Code>) -> Result<Fiber, String> {
        crate::mem::testing::reset(1 << 30);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| format!("{e:?}"))?;
        let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).map_err(|e| format!("{e:?}"))?, &meta).map_err(|(_, e)| format!("{e:?}"))?;
        setup(&vfs).map_err(|e| format!("{e:?}"))?;
        let cfg = Config { profile: 1, overrides: ov, grants, cwd: Some(b"/"), ..Config::default() };
        let sh = KRc::try_new_in(Shell::create(vfs, &cfg, 1 << 30).map_err(|e| format!("{e:?}"))?, &meta).map_err(|(_, e)| format!("{e:?}"))?;
        Fiber::spawn(sh, None, &Opts { script: b"exit $?", ..Opts::default() }).map_err(|e| format!("{e:?}"))
    }

    pub(crate) fn wf(v: &Vfs, p: &[u8], d: &[u8]) -> Result<(), Code> {
        v.op(Op::WriteFile { path: p, data: d, offset: None, truncate: true, mode: None, mtime_ms: None }).map(|_| ())
    }

    pub(crate) fn run_frame<F: CmdFrame + 'static>(f: &mut Fiber, frame: F, fuel: u64) -> Result<(i32, Status, Option<String>, usize), String> {
        let boxf = KBox::try_new_in(frame, f.live_budget()).map_err(|(_, e)| format!("{e:?}"))?;
        f.active = Some(dyn_frame(boxf));
        let mut yields = 0usize;
        loop {
            match f.run(fuel) {
                Step::Done(r) => return Ok((r.exit, r.status, r.limit_name.map(|s| s.as_str().into()), yields)),
                Step::OutOfFuel => yields += 1,
                Step::Host { .. } => return Err("unexpected host step".into()),
            }
        }
    }

    pub(crate) fn side(f: &Fiber, p: &[u8]) -> Result<DiffSide, String> {
        Ok(DiffSide::new(f.live_budget(), bytes_in(p, f.live_budget()).map_err(|e| format!("{e:?}"))?))
    }

    struct AcqFrame(Option<[DiffSide; 2]>, DiffAcquire);
    impl CmdFrame for AcqFrame {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, o: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            let s = self.0.as_mut().ok_or(Fail::Output)?;
            if let Some(p) = self.1.poll(ctx, s, o)? { return Ok(p); }
            Ok(CmdPoll::Done(i32::from(self.1.write_failure(ctx, s)?)))
        }
    }

    #[test]
    fn acquire_local_low_fuel_and_errors() -> TRes {
        let big: Vec<u8> = (0..40_000usize).map(|i| b'a' + (i % 23) as u8).collect();
        let mut f = fiber_with(0, &[], |v| { wf(v, b"/big", &big)?; wf(v, b"/dir/x", b"1") })?;
        let s = [side(&f, b"/big")?, side(&f, b"/big")?];
        let (exit, st, _, yields) = run_frame(&mut f, AcqFrame(Some(s), DiffAcquire::new()), 1)?;
        chk(exit == 0 && st == Status::Completed && yields >= 3, "low fuel multi-chunk")?;
        for (a, b, msg) in [("", "/big", "diff: : No such file or directory\n"), ("/a\0b", "/big", "diff: /a\0b: No such file or directory\n"), ("/dir", "/big", "diff: /dir: No such file or directory\n")] {
            let mut f2 = fiber_with(0, &[], |v| wf(v, b"/dir/x", b"1"))?;
            let s2 = [side(&f2, a.as_bytes())?, side(&f2, b.as_bytes())?];
            let (e2, _, _, _) = run_frame(&mut f2, AcqFrame(Some(s2), DiffAcquire::new()), 10_000)?;
            let mut err = Vec::new();
            f2.drain_output(true, 1024, |c| err.extend_from_slice(c));
            chk(e2 == 1 && err == msg.as_bytes(), a)?;
        }
        Ok(())
    }

    #[test]
    fn acquire_stdin_limits_and_host_mount() -> TRes {
        let mut f = fiber_with(0, &[("maxInputBytes", 6)], |v| wf(v, b"/a", b"ab"))?;
        f.write_stdin(b"123456", true).map_err(|e| format!("{e:?}"))?;
        let s = [side(&f, b"-")?, side(&f, b"-")?];
        let (e, st, _, _) = run_frame(&mut f, AcqFrame(Some(s), DiffAcquire::new()), 1000)?;
        chk(e == 0 && st == Status::Completed, "- - within cap")?;
        let mut f2 = fiber_with(0, &[("maxInputBytes", 6)], |v| wf(v, b"/a", b"ab"))?;
        f2.write_stdin(b"12345", true).map_err(|e| format!("{e:?}"))?;
        let s2 = [side(&f2, b"-")?, side(&f2, b"/a")?];
        let (_, st2, lim, _) = run_frame(&mut f2, AcqFrame(Some(s2), DiffAcquire::new()), 1000)?;
        chk(st2 == Status::LimitExceeded && lim.as_deref() == Some("maxInputBytes"), "stdin+file cap+1")?;

        struct L(Vec<BatchResult<'static>>);
        impl<'a> BatchList<'a, BatchResult<'a>> for L {
            fn len(&self) -> usize { self.0.len() }
            fn at(&'a self, i: usize) -> Option<BatchResult<'a>> {
                self.0.get(i).map(|r| match r { Ok(BatchOk::Data(d)) => Ok(BatchOk::Data(d)), Err((c, m)) => Err((*c, *m)), _ => Err((Code::Io, b"".as_slice())) })
            }
        }
        static PAY: [u8; 20_000] = [b'x'; 20_000];
        let mut f3 = fiber_with(G_HOST_FS, &[], |v| v.mount_host(b"/m", 1))?;
        let s3 = [side(&f3, b"/m/f")?, side(&f3, b"/m/f")?];
        let boxf = KBox::try_new_in(AcqFrame(Some(s3), DiffAcquire::new()), f3.live_budget()).map_err(|(_, e)| format!("{e:?}"))?;
        f3.active = Some(dyn_frame(boxf));
        let (mut step, mut calls) = (f3.run(10_000), 0usize);
        let res = loop {
            match step {
                Step::Done(r) => break r,
                Step::OutOfFuel => step = f3.run(10_000),
                Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => {
                    calls += 1;
                    let [BatchOp::ReadFile { offset, len, .. }] = ops.as_slice() else { return Err("bad op".into()); };
                    let st = (*offset as usize).min(PAY.len());
                    let rep = std::vec![Ok(BatchOk::Data(&PAY[st..(st + *len as usize).min(PAY.len())]))];
                    step = f3.resume(epoch, Outcome::Fs(&L(rep))).map_err(|e| format!("{e:?}"))?;
                }
                Step::Host { .. } => return Err("unexpected host".into()),
            }
        };
        chk(res.exit == 0 && calls == 4, "host 2 chunks per side")?;
        let mut f4 = fiber_with(0, &[], |v| v.mount_host(b"/m", 1))?;
        let s4 = [side(&f4, b"/m/f")?, side(&f4, b"/m/f")?];
        let (e4, _, _, _) = run_frame(&mut f4, AcqFrame(Some(s4), DiffAcquire::new()), 1000)?;
        chk(e4 == 1, "denied host mount")
    }

    struct Q(Option<[DiffSide; 2]>, DiffAcquire, DiffPrep, DiffStreamEq, bool);
    impl CmdFrame for Q {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, o: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            let s = self.0.as_mut().ok_or(Fail::Output)?;
            if let Some(p) = self.1.poll(ctx, s, o)? { return Ok(p); }
            if !self.2.poll(ctx, s, self.4)? { return Ok(CmdPoll::Yield); }
            Ok(self.3.poll(ctx, s, self.4)?.map_or(CmdPoll::Yield, |eq| CmdPoll::Done(i32::from(!eq))))
        }
    }

    /// Prep alone over preloaded sides: records the first key hash of each side.
    struct P(Option<[DiffSide; 2]>, DiffPrep, Rc<RefCell<Vec<u64>>>);
    impl CmdFrame for P {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            let s = self.0.as_mut().ok_or(Fail::Output)?;
            if !self.1.poll(ctx, s, true)? { return Ok(CmdPoll::Yield); }
            let mut got = self.2.borrow_mut();
            got.push(s[0].hashes.first().copied().unwrap_or(0));
            got.push(s[1].hashes.first().copied().unwrap_or(0));
            Ok(CmdPoll::Done(0))
        }
    }

    #[test]
    fn prep_unicode_sigma_boundary_and_stream_eq() -> TRes {
        let mut split_utf8 = vec![b'a'; STEP_BYTES - 1];
        split_utf8.extend_from_slice("Ä\n".as_bytes());
        let mut split_low = vec![b'a'; STEP_BYTES - 1];
        split_low.extend_from_slice("ä\n".as_bytes());
        for (a, b, fold, want) in [("/u1", "/u2", true, true), ("/s1", "/s2", true, false), ("/b1", "/b2", true, false), ("/w1", "/w2", true, true), ("/u1", "/u2", false, false)] {
            let mut fx = fiber_with(0, &[("maxArrayElements", 20)], |v| {
                wf(v, b"/u1", "Ä\nİ\nΟΣ\nK\nẞ\n".as_bytes())?; wf(v, b"/u2", "ä\ni\u{0307}\nος\nk\nß\n".as_bytes())?;
                wf(v, b"/s1", "AΣ\u{200B}B\n".as_bytes())?; wf(v, b"/s2", "aσ\u{200B}b\n".as_bytes())?;
                wf(v, b"/b1", &[0xff, 0x0a])?; wf(v, b"/b2", &[0xfe, 0x0a])?;
                wf(v, b"/w1", &split_utf8)?; wf(v, b"/w2", &split_low)
            })?;
            let s = [side(&fx, a.as_bytes())?, side(&fx, b.as_bytes())?];
            let prep = DiffPrep::new(fx.live_budget());
            let (e, st, _, _) = run_frame(&mut fx, Q(Some(s), DiffAcquire::new(), prep, DiffStreamEq::new(), fold), 1)?;
            chk(st == Status::Completed && e == i32::from(!want), a)?;
        }
        let mut f_lim = fiber_with(0, &[("maxArrayElements", 3)], |v| { wf(v, b"/a", b"1\n2\n3\n4\n")?; wf(v, b"/b", b"x\n") })?;
        let s_lim = [side(&f_lim, b"/a")?, side(&f_lim, b"/b")?];
        let prep = DiffPrep::new(f_lim.live_budget());
        let (_, st_l, lim, _) = run_frame(&mut f_lim, Q(Some(s_lim), DiffAcquire::new(), prep, DiffStreamEq::new(), false), 1000)?;
        chk(st_l == Status::LimitExceeded && lim.as_deref() == Some("maxArrayElements"), "line count limit")
    }

    #[test]
    fn prep_folded_long_line_flushes_in_checkpoints() -> TRes {
        // One 40 KiB line is three `STEP_BYTES` chunks, so normalization and the final key flush each
        // checkpoint per chunk: a fuel-starved prep resumes inside the flush and must hash exactly what
        // the unstarved run hashes (§4.3).
        let hi: Vec<u8> = (0..40_000usize).map(|i| if (i / 2) % 2 == 0 { b'A' } else { b'B' }).collect();
        let lo: Vec<u8> = hi.iter().map(|b| b.to_ascii_lowercase()).collect();
        let want = hash_step(FNV_OFF, &lo);
        let mut starved = 0usize;
        for fuel in [1u64, 10_000] {
            let mut f = fiber_with(0, &[], |_| Ok(()))?;
            let mut s = [side(&f, b"a")?, side(&f, b"b")?];
            s[0].data.try_append(&hi).map_err(|e| format!("{e:?}"))?;
            s[1].data.try_append(&lo).map_err(|e| format!("{e:?}"))?;
            let got = Rc::new(RefCell::new(Vec::new()));
            let frame = P(Some(s), DiffPrep::new(f.live_budget()), Rc::clone(&got));
            let (e, st, _, yields) = run_frame(&mut f, frame, fuel)?;
            chk(st == Status::Completed && e == 0, "prep completes")?;
            chk(got.borrow().as_slice() == [want, want].as_slice(), "incremental key hash")?;
            if fuel == 1 { starved = yields; }
        }
        // The uninterrupted single pass (the pre-fix shape) needs 12 resumes for this fixture; per-chunk
        // flush checkpoints need 18, so the floor separates the two shapes.
        chk(starved >= 15, &format!("flush checkpoints, yields {starved}"))
    }
    /// B1 (round 5): the end-of-line pass pays for the windows it reads and hashes, and nothing for a
    /// resume landing at end of line, so the run's total work cannot depend on the fuel slice. The
    /// review repro is one 40 000-byte line per side: 953 units at fuel 1 against 947 in one slice, so
    /// a `maxWorkUnits` cap between them failed only the starved run.
    #[test]
    fn prep_work_is_invariant_to_the_fuel_slice() -> TRes {
        let hi: Vec<u8> = (0..40_000usize).map(|i| if (i / 2) % 2 == 0 { b'A' } else { b'B' }).collect();
        let lo: Vec<u8> = hi.iter().map(|b| b.to_ascii_lowercase()).collect();
        let want = hash_step(FNV_OFF, &lo);
        let (mut work, mut slices) = ([0u64; 2], [0usize; 2]);
        for (slot, fuel) in [1u64, 1 << 20].into_iter().enumerate() {
            let mut f = fiber_with(0, &[("maxWorkUnits", 950)], |_| Ok(()))?;
            let mut s = [side(&f, b"a")?, side(&f, b"b")?];
            s[0].data.try_append(&hi).map_err(|e| format!("{e:?}"))?;
            s[1].data.try_append(&lo).map_err(|e| format!("{e:?}"))?;
            let got = Rc::new(RefCell::new(Vec::new()));
            let frame = P(Some(s), DiffPrep::new(f.live_budget()), Rc::clone(&got));
            let (e, st, lim, yields) = run_frame(&mut f, frame, fuel)?;
            chk(st == Status::Completed && e == 0 && lim.is_none(),
                &format!("fuel {fuel}: exit {e} status {st:?} limit {lim:?}"))?;
            chk(got.borrow().as_slice() == [want, want].as_slice(), &format!("fuel {fuel}: key hash"))?;
            work[slot] = f.work.get();
            slices[slot] = yields;
        }
        chk(slices[0] >= 15 && slices[1] == 0, &format!("slices {slices:?}"))?;
        chk(work[0] == work[1], &format!("work {} at fuel 1, {} in one slice", work[0], work[1]))
    }
    #[test]
    fn prep_meters_the_end_of_line_pass_of_a_long_folded_line() -> TRes {
        let n = 1 << 20;
        let mut f = fiber_with(0, &[], |_| Ok(()))?;
        let a: Vec<u8> = (0..n).map(|i| if i & 1 == 0 { b'a' } else { b'B' }).collect();
        let mut b: Vec<u8> = (0..n).map(|i| if i & 1 == 0 { b'A' } else { b'b' }).collect();
        let mut s = [side(&f, b"a")?, side(&f, b"b")?];
        s[0].data.try_append(&a).map_err(|e| format!("{e:?}"))?;
        s[1].data.try_append(&b).map_err(|e| format!("{e:?}"))?;
        let mut acq = DiffAcquire::new();
        acq.slot = 2;
        let before = f.work.get();
        let frame = Q(Some(s), acq, DiffPrep::new(f.live_budget()), DiffStreamEq::new(), true);
        let (e, st, _, yields) = run_frame(&mut f, frame, 1)?;
        let work = f.work.get() - before;
        let per_pass = (2 * n as u64) / BYTE_CHUNK as u64;
        chk(st == Status::Completed && e == 0, "a case-only 1 MiB line is equal under -i")?;
        chk(yields >= 2 * (n / STEP_BYTES), "the long line advances in bounded windows")?;
        // The scan, the normalization and the end-of-line key hash are three metered passes; the aligned
        // comparison adds a fourth. A single-shot finalization charges only the first two.
        chk(work >= 3 * per_pass, "the end-of-line hash and key transfer consume work")?;
        b[n - 1] = b'z';
        let mut f2 = fiber_with(0, &[], |_| Ok(()))?;
        let mut s2 = [side(&f2, b"a")?, side(&f2, b"c")?];
        s2[0].data.try_append(&a).map_err(|e| format!("{e:?}"))?;
        s2[1].data.try_append(&b).map_err(|e| format!("{e:?}"))?;
        let mut acq2 = DiffAcquire::new();
        acq2.slot = 2;
        let frame2 = Q(Some(s2), acq2, DiffPrep::new(f2.live_budget()), DiffStreamEq::new(), true);
        let (e2, st2, _, _) = run_frame(&mut f2, frame2, 1)?;
        chk(st2 == Status::Completed && e2 == 1, "a tail difference past one window is reported")
    }
}
