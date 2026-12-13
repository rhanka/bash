//! Resumable forward Myers edit search, flat triangular trace, and change aggregation for `diff`.
use super::super::support;
use super::super::{CmdCtx, CmdPoll};
use super::input::{cmp_chunks_step, DiffSide};
use crate::fiber::Fail;
use crate::limits::I_ARRAY_ELEMENTS;
use crate::mem::{Budget, KVec, MemError};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Change { pub old_start: u64, pub old_end: u64, pub new_start: u64, pub new_end: u64 }

pub(crate) fn chg_count(flat: &KVec<u64>) -> usize { flat.len() / 4 }

pub(crate) fn chg_at(flat: &KVec<u64>, i: usize) -> Option<Change> {
    let at = i.checked_mul(4)?;
    Some(Change { old_start: flat.get(at).copied()?, old_end: flat.get(at + 1).copied()?, new_start: flat.get(at + 2).copied()?, new_end: flat.get(at + 3).copied()? })
}

fn push_change(ctx: &CmdCtx<'_>, flat: &mut KVec<u64>, c: Change, max_arr: u64) -> Result<(), Fail> {
    if chg_count(flat) as u64 >= max_arr { return Err(support::limit(ctx, "diff", "change count", max_arr, false, "maxArrayElements")); }
    flat.try_extend_from_slice(&[c.old_start, c.old_end, c.new_start, c.new_end])?;
    Ok(())
}

fn row_base(d: usize) -> Result<usize, Fail> {
    d.checked_mul(d.checked_add(1).ok_or(Fail::Mem(MemError::Overflow))?).map(|n| n / 2).ok_or(Fail::Mem(MemError::Overflow))
}

fn pred(trace: &KVec<u64>, d: usize, i: usize) -> Result<(bool, usize, u64), Fail> {
    let prev = row_base(d - 1)?;
    let left = if i > 0 { trace.get(prev + i - 1).copied() } else { None };
    let right = if i < d { trace.get(prev + i).copied() } else { None };
    let ins = i == 0 || (i < d && left < right);
    let pi = if ins { i } else { i - 1 };
    let px = if ins { right.unwrap_or(0) } else { left.unwrap_or(0) };
    Ok((ins, pi, px))
}

fn coord_y(x: u64, d: usize, i: usize) -> Result<u64, Fail> {
    x.checked_add(d as u64).and_then(|v| v.checked_sub(2 * i as u64)).ok_or(Fail::Mem(MemError::Overflow))
}

fn step_op(ctx: &mut CmdCtx<'_>, ops: &mut u16) -> Result<bool, Fail> {
    if *ops >= 256 || ctx.should_yield() { return Ok(false); }
    ctx.charge_work(1)?;
    ctx.fiber.burn_ticks(1);
    *ops += 1;
    Ok(true)
}

fn lines_eq_step(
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

/// Resumable forward Myers search, retrace, and bounded reversal into `changes`.
pub(crate) struct DiffEdit {
    phase: u8, d: usize, i: usize, snake: bool, x: u64, y: u64, cmp_pos: u64,
    cur_i: usize, cur_x: u64, open: Option<Change>, rev_i: usize,
    trace: KVec<u64>, pub changes: KVec<u64>,
}

impl DiffEdit {
    pub(crate) fn new(budget: &Budget) -> Self {
        Self {
            phase: 0, d: 0, i: 0, snake: false, x: 0, y: 0, cmp_pos: 0, cur_i: 0, cur_x: 0,
            open: None, rev_i: 0, trace: KVec::new_in(budget), changes: KVec::new_in(budget),
        }
    }

    fn release_trace(&mut self) {
        self.trace.clear();
        self.trace.shrink_to_fit();
    }

    pub(crate) fn poll(&mut self, ctx: &mut CmdCtx<'_>, sides: &[DiffSide; 2], fold: bool) -> Result<Option<CmdPoll>, Fail> {
        let max_arr = ctx.limits().vals[I_ARRAY_ELEMENTS];
        let (n, m) = (sides[0].line_count() as u64, sides[1].line_count() as u64);
        if self.phase == 0 {
            if n == 0 && m == 0 { self.phase = 4; }
            else if n == 0 || m == 0 {
                push_change(ctx, &mut self.changes, Change { old_start: 0, old_end: n, new_start: 0, new_end: m }, max_arr)?;
                self.phase = 4;
            } else { self.phase = 1; }
        }
        let mut ops = 0u16;
        while self.phase == 1 {
            if !self.snake {
                if !step_op(ctx, &mut ops)? { return Ok(Some(CmdPoll::Yield)); }
                let (sx, sy) = if self.d == 0 { (0, 0) } else {
                    let (ins, _, px) = pred(&self.trace, self.d, self.i)?;
                    let x = if ins { px } else { px.checked_add(1).ok_or(Fail::Mem(MemError::Overflow))? };
                    (x, coord_y(x, self.d, self.i)?)
                };
                self.x = sx;
                self.y = sy;
                self.cmp_pos = 0;
                self.snake = true;
            }
            while self.x < n && self.y < m {
                if self.cmp_pos == 0 && !step_op(ctx, &mut ops)? { return Ok(Some(CmdPoll::Yield)); }
                match lines_eq_step(ctx, sides, fold, self.x as usize, self.y as usize, &mut self.cmp_pos)? {
                    None => return Ok(Some(CmdPoll::Yield)),
                    Some(true) => { self.x += 1; self.y += 1; self.cmp_pos = 0; }
                    Some(false) => { self.cmp_pos = 0; break; }
                }
            }
            if self.trace.len() as u64 >= max_arr {
                return Err(support::limit(ctx, "diff", "edit trace", max_arr, false, "maxArrayElements"));
            }
            self.trace.try_push(self.x)?;
            self.snake = false;
            if self.x >= n && self.y >= m {
                if self.d == 0 { self.release_trace(); self.phase = 4; }
                else { self.cur_i = self.i; self.cur_x = self.x; self.open = None; self.phase = 2; }
                break;
            }
            if self.i < self.d { self.i += 1; } else {
                self.d = self.d.checked_add(1).ok_or(Fail::Mem(MemError::Overflow))?;
                self.i = 0;
            }
        }
        Ok(None)
    }
}
