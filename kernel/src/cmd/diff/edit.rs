//! Resumable forward Myers edit search, flat triangular trace, and change aggregation for `diff`.
use super::super::{CmdCtx, CmdPoll};
use super::input::{arr_limit, lines_eq_step, DiffSide};
use crate::fiber::Fail;
use crate::limits::I_ARRAY_ELEMENTS;
use crate::mem::{headroom, Budget, KVec, MemError};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Change { pub old_start: u64, pub old_end: u64, pub new_start: u64, pub new_end: u64 }

pub(crate) fn chg_count(flat: &KVec<u64>) -> usize { flat.len() / 4 }

pub(crate) fn chg_at(flat: &KVec<u64>, i: usize) -> Option<Change> {
    let at = i.checked_mul(4)?;
    let &[old_start, old_end, new_start, new_end] = flat.get(at..at.checked_add(4)?)? else { return None; };
    Some(Change { old_start, old_end, new_start, new_end })
}

fn push_change(ctx: &CmdCtx<'_>, flat: &mut KVec<u64>, c: Change, max_arr: u64) -> Result<(), Fail> {
    if chg_count(flat) as u64 >= max_arr { return Err(arr_limit(ctx, "change count", max_arr)); }
    flat.try_extend_from_slice(&[c.old_start, c.old_end, c.new_start, c.new_end])?;
    Ok(())
}

/// Trace index of `d`'s predecessor on diagonal `i`. Bounds (no overflow, no underflow): `d` only
/// grows while `trace.len() < max_array_elements` (checked before every push, §5.7), so both the
/// triangular offset and the diagonal indices stay far below `usize::MAX`; `i <= d` always holds
/// because the caller increments `i` only while `i < d`.
fn pred(trace: &KVec<u64>, d: usize, i: usize) -> (bool, usize, u64) {
    let prev = (d - 1) * d / 2;
    let left = if i > 0 { trace.get(prev + i - 1).copied() } else { None };
    let right = if i < d { trace.get(prev + i).copied() } else { None };
    let ins = i == 0 || (i < d && left < right);
    (ins, if ins { i } else { i - 1 }, if ins { right } else { left }.unwrap_or(0))
}

/// `y = x + d - 2i` on diagonal `i`. Bounds: `x <= n` and `d <= n + m` (both line counts, themselves
/// capped by `maxArrayElements`), and `2i <= 2d`, so a legal path never reaches `u64::MAX`; the
/// saturating arithmetic only keeps a hypothetical out-of-range state from wrapping.
fn coord_y(x: u64, d: usize, i: usize) -> u64 {
    x.saturating_add(d as u64).saturating_sub(2 * i as u64)
}

fn step_op(ctx: &mut CmdCtx<'_>, ops: &mut u16) -> Result<bool, Fail> {
    if *ops >= 256 || ctx.should_yield() { return Ok(false); }
    ctx.charge_work(1)?;
    ctx.fiber.burn_ticks(1);
    *ops += 1;
    Ok(true)
}

/// Resumable forward Myers search, retrace, and bounded reversal into `changes`.
pub(crate) struct DiffEdit {
    phase: u8, d: usize, i: usize, snake: bool, has_open: bool, x: u64, y: u64, cmp_pos: u64,
    cur_i: usize, cur_x: u64, open: Change, rev_i: usize,
    trace: KVec<u64>, pub changes: KVec<u64>,
}

impl DiffEdit {
    pub(crate) fn new(budget: &Budget) -> Self {
        Self {
            phase: 0, d: 0, i: 0, snake: false, has_open: false, x: 0, y: 0, cmp_pos: 0, cur_i: 0, cur_x: 0,
            open: Change { old_start: 0, old_end: 0, new_start: 0, new_end: 0 },
            rev_i: 0, trace: KVec::new_in(budget), changes: KVec::new_in(budget),
        }
    }

    /// §4.1: both containers own a cloned `Budget` handle, so the replacements are empty containers on
    /// the transfer account: the released ones free their block, release their charge and drop their
    /// handle instead of leaving the live budget node behind the discarded frame.
    pub(crate) fn release(&mut self) {
        let idle = headroom();
        self.trace = KVec::new_in(&idle);
        self.changes = KVec::new_in(&idle);
    }

    fn release_trace(&mut self) {
        self.trace.clear();
        self.trace.shrink_to_fit();
    }

    #[inline(never)]
    pub(crate) fn poll(&mut self, ctx: &mut CmdCtx<'_>, sides: &[DiffSide; 2], fold: bool) -> Result<bool, Fail> {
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
                if !step_op(ctx, &mut ops)? { return Ok(false); }
                let (sx, sy) = if self.d == 0 { (0, 0) } else {
                    let (ins, _, px) = pred(&self.trace, self.d, self.i);
                    let x = px + u64::from(!ins);
                    (x, coord_y(x, self.d, self.i))
                };
                self.x = sx;
                self.y = sy;
                self.cmp_pos = 0;
                self.snake = true;
            }
            while self.x < n && self.y < m {
                if self.cmp_pos == 0 && !step_op(ctx, &mut ops)? { return Ok(false); }
                match lines_eq_step(ctx, sides, fold, self.x as usize, self.y as usize, &mut self.cmp_pos)? {
                    None => return Ok(false),
                    Some(true) => { self.x += 1; self.y += 1; self.cmp_pos = 0; }
                    Some(false) => { self.cmp_pos = 0; break; }
                }
            }
            if self.trace.len() as u64 >= max_arr { return Err(arr_limit(ctx, "edit trace", max_arr)); }
            self.trace.try_push(self.x)?;
            self.snake = false;
            if self.x >= n && self.y >= m {
                if self.d == 0 { self.release_trace(); self.phase = 4; }
                else { self.cur_i = self.i; self.cur_x = self.x; self.has_open = false; self.phase = 2; }
                break;
            }
            if self.i < self.d { self.i += 1; } else {
                self.d = self.d.checked_add(1).ok_or(Fail::Mem(MemError::Overflow))?;
                self.i = 0;
            }
        }
        while self.phase == 2 {
            if self.d == 0 {
                if self.has_open { push_change(ctx, &mut self.changes, self.open, max_arr)?; self.has_open = false; }
                self.release_trace();
                self.rev_i = 0;
                self.phase = 3;
                break;
            }
            if !step_op(ctx, &mut ops)? { return Ok(false); }
            let (ins, prev_i, prev_x) = pred(&self.trace, self.d, self.cur_i);
            let prev_y = coord_y(prev_x, self.d - 1, prev_i);
            let (mid_x, mid_y) = (prev_x + u64::from(!ins), prev_y + u64::from(ins));
            if self.has_open && self.cur_x > mid_x {
                push_change(ctx, &mut self.changes, self.open, max_arr)?;
                self.has_open = false;
            }
            if self.has_open {
                self.open.old_start = prev_x;
                self.open.new_start = prev_y;
            } else {
                self.open = Change { old_start: prev_x, old_end: mid_x, new_start: prev_y, new_end: mid_y };
                self.has_open = true;
            }
            self.d -= 1;
            self.cur_i = prev_i;
            self.cur_x = prev_x;
        }
        while self.phase == 3 {
            let cnt = chg_count(&self.changes);
            if self.rev_i >= cnt / 2 { self.phase = 4; break; }
            if !step_op(ctx, &mut ops)? { return Ok(false); }
            let (a, b) = (self.rev_i * 4, (cnt - 1 - self.rev_i) * 4);
            let sl = self.changes.as_mut_slice();
            for k in 0..4 { sl.swap(a + k, b + k); }
            self.rev_i += 1;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::input::{tests::{chk, fiber_with, run_frame, side, TRes}, DiffPrep};
    use super::super::super::CmdFrame;
    use crate::fiber::{Outcome, Status};
    use std::{cell::RefCell, rc::Rc, vec::Vec};

    pub(crate) struct EditRun(Option<[DiffSide; 2]>, DiffPrep, DiffEdit, bool, Rc<RefCell<Vec<Change>>>);
    impl CmdFrame for EditRun {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            let s = self.0.as_mut().ok_or(Fail::Output)?;
            if !self.1.poll(ctx, s, self.3)? { return Ok(CmdPoll::Yield); }
            if !self.2.poll(ctx, s, self.3)? { return Ok(CmdPoll::Yield); }
            let mut out = self.4.borrow_mut();
            for i in 0..chg_count(&self.2.changes) { if let Some(c) = chg_at(&self.2.changes, i) { out.push(c); } }
            Ok(CmdPoll::Done(0))
        }
    }

    fn run_edit(a: &[u8], b: &[u8], fold: bool, ov: &[(&str, u64)], fuel: u64) -> Result<(Vec<Change>, Status, Option<String>, usize), String> {
        let mut f = fiber_with(0, ov, |_| Ok(()))?;
        let mut s = [side(&f, b"a")?, side(&f, b"b")?];
        if !a.is_empty() { s[0].data.try_append(a).map_err(|e| std::format!("{e:?}"))?; }
        if !b.is_empty() { s[1].data.try_append(b).map_err(|e| std::format!("{e:?}"))?; }
        let out = Rc::new(RefCell::new(Vec::new()));
        let frame = EditRun(Some(s), DiffPrep::new(f.live_budget()), DiffEdit::new(f.live_budget()), fold, Rc::clone(&out));
        let (_, st, lim, yields) = run_frame(&mut f, frame, fuel)?;
        let res = out.borrow().clone();
        Ok((res, st, lim, yields))
    }

    #[test]
    fn case_12_ties_and_empty_sides() -> TRes {
        let c = |os, oe, ns, ne| Change { old_start: os, old_end: oe, new_start: ns, new_end: ne };
        for (a, b, want) in [
            (&b"0\n0\n"[..], &b"1\n0\n"[..], std::vec![c(0, 0, 0, 1), c(1, 2, 2, 2)]),
            (b"0\n1\n", b"1\n0\n", std::vec![c(0, 1, 0, 0), c(2, 2, 1, 2)]),
            (b"0\n", b"1\n0\n0\n", std::vec![c(0, 0, 0, 1), c(1, 1, 2, 3)]),
            (b"", b"a\nb\n", std::vec![c(0, 0, 0, 2)]),
            (b"a\nb\n", b"", std::vec![c(0, 2, 0, 0)]),
            (b"a\n", b"a\n", std::vec![]),
        ] {
            let (got, st, _, _) = run_edit(a, b, false, &[], 10_000)?;
            chk(st == Status::Completed && got == want, "tie/empty fixture")?;
        }
        Ok(())
    }

    #[test]
    fn myers_961_binary_pairs() -> TRes {
        let mut seqs: Vec<Vec<u8>> = Vec::new();
        for len in 0..=4usize {
            for mask in 0..(1usize << len) {
                let mut v = Vec::new();
                for bit in 0..len { v.push(if (mask >> bit) & 1 == 0 { b'0' } else { b'1' }); }
                seqs.push(v);
            }
        }
        let to_bytes = |v: &[u8]| v.iter().flat_map(|&b| [b, b'\n']).collect::<Vec<u8>>();
        for a in &seqs {
            for b in &seqs {
                let (ba, bb) = (to_bytes(a), to_bytes(b));
                let (chgs, st, _, _) = run_edit(&ba, &bb, false, &[], 10_000)?;
                chk(st == Status::Completed, "961 status")?;
                let (mut recon, mut oa, mut ob, mut dist) = (Vec::new(), 0usize, 0usize, 0usize);
                for c in &chgs {
                    let (os, oe, ns, ne) = (c.old_start as usize, c.old_end as usize, c.new_start as usize, c.new_end as usize);
                    chk(os >= oa && oe >= os && ns >= ob && ne >= ns && os - oa == ns - ob, "monotone")?;
                    while oa < os { chk(a[oa] == b[ob], "eq gap")?; recon.push(a[oa]); oa += 1; ob += 1; }
                    recon.extend_from_slice(&b[ns..ne]);
                    dist += (oe - os) + (ne - ns);
                    oa = oe; ob = ne;
                }
                while oa < a.len() { chk(ob < b.len() && a[oa] == b[ob], "tail eq")?; recon.push(a[oa]); oa += 1; ob += 1; }
                chk(ob == b.len() && recon == *b, "reconstruct")?;
                let mut dp = [[0usize; 5]; 5];
                for i in 0..=a.len() { dp[i][0] = i; }
                for j in 0..=b.len() { dp[0][j] = j; }
                for i in 1..=a.len() {
                    for j in 1..=b.len() {
                        dp[i][j] = if a[i - 1] == b[j - 1] { dp[i - 1][j - 1] } else { 1 + dp[i - 1][j].min(dp[i][j - 1]) };
                    }
                }
                chk(dist == dp[a.len()][b.len()], "optimal edit distance")?;
            }
        }
        Ok(())
    }

    #[test]
    fn collision_long_snake_fold_and_limits() -> TRes {
        let mut f = fiber_with(0, &[], |_| Ok(()))?;
        let mut s = [side(&f, b"a")?, side(&f, b"b")?];
        s[0].data.try_append(b"alpha\n").map_err(|e| std::format!("{e:?}"))?;
        s[1].data.try_append(b"omega\n").map_err(|e| std::format!("{e:?}"))?;
        struct Collide(Option<[DiffSide; 2]>, DiffPrep, DiffEdit, Rc<RefCell<Vec<Change>>>);
        impl CmdFrame for Collide {
            fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
                let s = self.0.as_mut().ok_or(Fail::Output)?;
                if !self.1.poll(ctx, s, false)? { return Ok(CmdPoll::Yield); }
                if let Some(h) = s[0].hashes.first().copied() { if let Some(slot) = s[1].hashes.as_mut_slice().first_mut() { *slot = h; } }
                if !self.2.poll(ctx, s, false)? { return Ok(CmdPoll::Yield); }
                s[0].release_keys();
                let mut out = self.3.borrow_mut();
                for i in 0..chg_count(&self.2.changes) { if let Some(c) = chg_at(&self.2.changes, i) { out.push(c); } }
                Ok(CmdPoll::Done(0))
            }
        }
        let out = Rc::new(RefCell::new(Vec::new()));
        let frame = Collide(Some(s), DiffPrep::new(f.live_budget()), DiffEdit::new(f.live_budget()), Rc::clone(&out));
        let (_, st, _, _) = run_frame(&mut f, frame, 10_000)?;
        chk(st == Status::Completed && out.borrow().as_slice() == [Change { old_start: 0, old_end: 1, new_start: 0, new_end: 1 }], "collision rejected")?;

        let mut big = vec![b'z'; 20_000];
        big.push(b'\n');
        let (mut big_a, mut big_b) = (big.clone(), big);
        big_a.extend_from_slice(b"old\n");
        big_b.extend_from_slice(b"new\n");
        let (ch, st_b, _, yields) = run_edit(&big_a, &big_b, false, &[], 1)?;
        chk(st_b == Status::Completed && yields >= 2 && ch == [Change { old_start: 1, old_end: 2, new_start: 1, new_end: 2 }], "long snake fuel")?;

        let (ch_i, st_i, _, _) = run_edit(b"Alpha\nBETA\nDELTA", b"alpha\nEDIT\ndelta", true, &[], 10_000)?;
        chk(st_i == Status::Completed && ch_i == [Change { old_start: 1, old_end: 2, new_start: 1, new_end: 2 }], "-i edit")?;

        let (_, st_tr, lim_tr, _) = run_edit(b"1\n2\n3\n", b"a\nb\nc\n", false, &[("maxArrayElements", 8)], 10_000)?;
        chk(st_tr == Status::LimitExceeded && lim_tr.as_deref() == Some("maxArrayElements"), "trace cap")?;

        let f_ch = fiber_with(0, &[], |_| Ok(()))?;
        let mut chv = KVec::new_in(f_ch.live_budget());
        let ctx_ch = CmdCtx { fiber: &mut { f_ch }, xpg_echo: false };
        let c0 = Change { old_start: 0, old_end: 1, new_start: 0, new_end: 1 };
        push_change(&ctx_ch, &mut chv, c0, 1).map_err(|e| std::format!("{e:?}"))?;
        chk(push_change(&ctx_ch, &mut chv, c0, 1).is_err(), "change cap")?;

        let (_, st_w, lim_w, _) = run_edit(b"1\n2\n3\n", b"a\nb\nc\n", false, &[("maxWorkUnits", 15)], 10_000)?;
        chk(st_w == Status::LimitExceeded && lim_w.as_deref() == Some("maxWorkUnits"), "work cap")
    }
}
