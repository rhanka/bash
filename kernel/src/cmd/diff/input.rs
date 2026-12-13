//! Bounded two-slot input acquisition, line indexing, `-i` key normalization, and aligned comparison for `diff`.
use super::super::support::{self, lines::{ix_at, ix_count, LineIx}};
use super::super::{CmdCtx, CmdPoll, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::Code;
use crate::limits::{I_ARRAY_ELEMENTS, I_INPUT_BYTES};
use crate::mem::{Budget, KBytes, KChunks, KVec, MemError};

pub(crate) const STEP_BYTES: usize = 16_384;
pub(crate) const FNV_OFF: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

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
        let start = i.checked_sub(1).and_then(|p| self.key_ends.get(p).copied()).unwrap_or(0);
        Some((start, self.key_ends.get(i).copied()?, ix.had_nl))
    }

    pub(crate) fn key_chunks(&self, fold: bool) -> &KChunks { if fold { &self.keys } else { &self.data } }

    pub(crate) fn release_keys(&mut self) {
        self.keys = KChunks::new_in(self.keys.budget());
        self.key_ends.clear();
        self.key_ends.shrink_to_fit();
        self.hashes.clear();
        self.hashes.shrink_to_fit();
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

    pub(crate) fn poll(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        sides: &mut [DiffSide; 2],
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        let max_in = ctx.limits().vals[I_INPUT_BYTES];
        while self.slot < 2 && self.failed.is_none() {
            if let Some(vfs) = self.in_flight.as_mut() {
                if outcome.is_none() && ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(Some(poll)),
                    VfsPoll::Ready(reply) => match reply {
                        Ok(VfsReply::Chunk(chunk, eof)) => {
                            ctx.charge_work((chunk.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
                            self.aggregate = self.aggregate.saturating_add(chunk.len() as u64);
                            if !chunk.is_empty() { sides[self.slot as usize].data.try_append(&chunk)?; }
                            if eof { self.in_flight = None; self.slot += 1; }
                        }
                        Ok(_) => { self.in_flight = None; self.failed = Some((self.slot, Code::Io)); }
                        Err(Code::TooLarge) => {
                            self.in_flight = None;
                            return Err(support::limit(ctx, "diff", "aggregate input size", max_in, true, "maxInputBytes"));
                        }
                        Err(Code::NoSpace) => { self.in_flight = None; return Err(Fail::Mem(MemError::Ceiling)); }
                        Err(code) => { self.in_flight = None; self.failed = Some((self.slot, code)); }
                    },
                }
                continue;
            }
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            let op = sides[self.slot as usize].operand.as_slice();
            if op == b"-" {
                if self.slot == 1 && sides[0].operand.as_slice() == b"-" {
                    self.same_stdin = true;
                    self.slot = 2;
                    break;
                }
                let budget = ctx.live_budget().clone();
                let data = core::mem::replace(ctx.stdin(), KChunks::new_in(&budget));
                if data.len() > max_in.saturating_sub(self.aggregate) {
                    return Err(support::limit(ctx, "diff", "aggregate input size", max_in, true, "maxInputBytes"));
                }
                self.aggregate = self.aggregate.saturating_add(data.len());
                ctx.charge_work(data.len().div_ceil(BYTE_CHUNK as u64).max(1))?;
                sides[self.slot as usize].data = data;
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

/// Resumable line indexer and per-line hash builder.
pub(crate) struct DiffPrep {
    phase: u8,
    side: usize,
    pos: u64,
    line_start: u64,
    line_hash: u64,
    total_lines: u64,
}

impl DiffPrep {
    pub(crate) fn new(_budget: &Budget) -> Self {
        Self { phase: 0, side: 0, pos: 0, line_start: 0, line_hash: FNV_OFF, total_lines: 0 }
    }

    pub(crate) fn poll(&mut self, ctx: &mut CmdCtx<'_>, sides: &mut [DiffSide; 2], fold: bool) -> Result<Option<CmdPoll>, Fail> {
        let max_arr = ctx.limits().vals[I_ARRAY_ELEMENTS];
        let mut buf = [0u8; STEP_BYTES];
        if self.phase == 0 {
            while self.side < 2 {
                if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
                let s = &mut sides[self.side];
                let n = s.data.read_at(self.pos, &mut buf);
                if n == 0 {
                    if self.line_start < s.data.len() {
                        if self.total_lines >= max_arr {
                            return Err(support::limit(ctx, "diff", "line count", max_arr, false, "maxArrayElements"));
                        }
                        s.lines.try_extend_from_slice(&[self.line_start, s.data.len(), 0])?;
                        if !fold { s.hashes.try_push(self.line_hash)?; }
                        self.total_lines += 1;
                    }
                    self.side += 1;
                    self.pos = 0;
                    self.line_start = 0;
                    self.line_hash = FNV_OFF;
                    continue;
                }
                ctx.charge_work((n as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
                let mut scan = 0usize;
                while let Some(rel) = buf.get(scan..n).and_then(|w| w.iter().position(|&b| b == b'\n')) {
                    let end = scan + rel;
                    if !fold { self.line_hash = hash_step(self.line_hash, &buf[scan..end]); }
                    if self.total_lines >= max_arr {
                        return Err(support::limit(ctx, "diff", "line count", max_arr, false, "maxArrayElements"));
                    }
                    let nl = self.pos + end as u64;
                    s.lines.try_extend_from_slice(&[self.line_start, nl, 1])?;
                    if !fold { s.hashes.try_push(self.line_hash)?; self.line_hash = FNV_OFF; }
                    self.total_lines += 1;
                    self.line_start = nl + 1;
                    scan = end + 1;
                }
                if !fold && scan < n { self.line_hash = hash_step(self.line_hash, &buf[scan..n]); }
                self.pos += n as u64;
            }
            self.phase = 1;
        }
        Ok(None)
    }
}
