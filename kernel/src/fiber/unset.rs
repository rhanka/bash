//! `unset` (L6a-2, §5.5): variable-first target, `-v`/`-f`/`-n`, element subscripts,
//! cross-frame cell retire and prefix temp-env peel.
use super::array::{index_from_end, MAX_SAFE_INT};
use super::scope::SavedCell;
use super::*;

/// First scope entry binding a name (§5.5.1 item 3).
enum Holder {
    /// An active cell of frame `i`; the flag is set when no function frame intervenes, i.e. the
    /// cell belongs to the current frame.
    Cell(usize, bool),
    /// The prefix temp-env entry of frame `i`.
    Undo(usize),
    /// A retired cell: its binding was already restored, and it still shadows the frames beneath.
    Retired,
}

impl Fiber {
    fn unset_holder(&self, name: &[u8]) -> Option<Holder> {
        self.next_holder(name, None)
    }

    /// First scope entry binding `name`, reading the cell of frame `skip` as absent.
    fn next_holder(&self, name: &[u8], skip: Option<usize>) -> Option<Holder> {
        let mut seen = false;
        for (i, f) in self.vm.frames.iter().enumerate().rev() {
            match f {
                Frame::Func(fr) => {
                    if Some(i) != skip {
                        if let Some(c) = fr.cells.get(name) {
                            if c.fully_unset {
                                return Some(Holder::Retired);
                            }
                            return Some(Holder::Cell(i, !seen));
                        }
                    }
                    seen = true;
                }
                Frame::Restore { undo, .. } if undo.position(name).is_some() => return Some(Holder::Undo(i)),
                Frame::SubshellEnd(_) | Frame::StageEnd(_) | Frame::SubstEnd(_) => break,
                _ => {}
            }
        }
        None
    }

    /// True when the cell of frame `i` recorded a materialised prefix temp-env binding (§4.1):
    /// a same-frame `unset` then retires it and reveals that binding (§5.5.1 item 3).
    fn cell_revealed(&self, i: usize, t: &[u8]) -> bool {
        match &self.vm.frames[i] {
            Frame::Func(fr) => fr.cells.get(t).is_some_and(|c| c.temp_env_revealed && !c.fully_unset),
            _ => false,
        }
    }

    fn wipe(&mut self, t: &[u8], declared: bool) {
        if let Some(p) = self.env.position(t) {
            drop(self.env.remove_at(p));
        }
        drop(self.arrays.arrays.remove(t));
        self.arrays.clear_attr(t, VarAttrs::EXPORTED | if declared { VarAttrs::DECLARED } else { 0 });
    }

    /// Work units of the frame-pop retire or temp-env peel `unset` anticipates (§4.2, S3/S4).
    fn holder_work(&self, t: &[u8]) -> u64 {
        1 + Self::name_work(t.len(), self.env.len(), 3) as u64
    }

    /// Turns the cell of frame `i` into a non-restoring tombstone (§4.1 item 5), revealing the
    /// binding it saved. The caller charges `holder_work` first, so no budget failure follows.
    fn retire(&mut self, i: usize, t: &[u8]) -> Result<(), Fail> {
        let Frame::Func(fr) = &mut self.vm.frames[i] else { return Ok(()) };
        let Some(pos) = fr.cells.position(t) else { return Ok(()) };
        let name = fr.cells.entry(pos).map(|(n, _)| n.clone());
        let tomb = SavedCell { scalar: None, array: None, restore_credit: Credit::new(&self.live), was_exported: false, was_global_declared: false, temp_env_revealed: false, local_valued: Cell::new(false), fully_unset: true };
        let old = fr.cells.replace_at(pos, tomb);
        let mut err = None;
        if let Some(n) = name {
            reserve_scope(|| self.restore_cell(&n, old, true, &mut err));
        }
        err.map_or(Ok(()), |e| Err(Fail::Mem(e)))
    }

    /// Peels the innermost prefix temp-env entry of `t`, revealing the binding it saved (§5.5.1
    /// item 3). The caller charges `holder_work` first.
    fn peel(&mut self, t: &[u8]) -> Result<(), Fail> {
        let mut hit = None;
        for f in self.vm.frames.iter_mut().rev() {
            match f {
                Frame::Restore { undo, .. } => if let Some(p) = undo.position(t) { hit = Some(undo.remove_at(p)); break; },
                Frame::SubshellEnd(_) | Frame::StageEnd(_) | Frame::SubstEnd(_) => break,
                _ => {}
            }
        }
        let mut err = None;
        if let Some((n, prev)) = hit {
            self.restore_env_slot(&n, prev, &mut err);
        }
        err.map_or(Ok(()), |e| Err(Fail::Mem(e)))
    }

    /// Writes the innermost prefix temp-env binding of `t` back to `env` while its `Frame::Restore`
    /// entry stays in place, so the frame still restores the pre-call binding when it finishes.
    /// The caller charges `holder_work` first.
    fn reveal_frame_slot(&mut self, t: &[u8]) -> Result<(), Fail> {
        let mut hit = None;
        for f in self.vm.frames.iter().rev() {
            match f {
                Frame::Restore { undo, .. } => if let Some(p) = undo.position(t) { hit = undo.entry(p).map(|(n, v)| (n.clone(), v.clone())); break; },
                Frame::SubshellEnd(_) | Frame::StageEnd(_) | Frame::SubstEnd(_) => break,
                _ => {}
            }
        }
        let mut err = None;
        if let Some((n, prev)) = hit {
            self.restore_env_slot(&n, prev, &mut err);
        }
        err.map_or(Ok(()), |e| Err(Fail::Mem(e)))
    }

    /// Variable-first `unset` recognises an existing variable by its live binding and attributes
    /// (§5.5.1 item 1): a cell whose value a same-frame `unset` already removed is not one.
    fn unset_known(&self, name: &[u8]) -> bool {
        self.env.get(name).is_some()
            || self.arrays.arrays.contains_key(name)
            || self.arrays.has_attr(name, VarAttrs::DECLARED | VarAttrs::NAMEREF)
    }

    /// True when the cell of frame `i` saved an unread prefix binding, a declaration then gave the
    /// local its own value, a read or a write materialised that value, and the call prefix is still
    /// the next holder: a same-frame `unset` then reveals the pre-call binding.
    fn cell_reveals_prefix(&self, i: usize, t: &[u8]) -> bool {
        let valued = match &self.vm.frames[i] {
            Frame::Func(fr) => fr.cells.get(t).is_some_and(|c| c.local_valued.get() && !c.fully_unset),
            _ => false,
        };
        valued && self.env.get(t).is_some_and(|e| e.materialized.get())
            && matches!(self.next_holder(t, Some(i)), Some(Holder::Undo(_)))
    }

    /// One whole-variable `unset <target>` (§5.5.1 item 3). Every work charge happens before the
    /// first mutation, so an exhausted budget leaves the fiber bindings untouched (`exit 126`).
    #[inline(never)]
    fn unset_var(&mut self, t: &[u8]) -> Result<(), Fail> {
        let unit = self.holder_work(t);
        match self.unset_holder(t) {
            None => {
                self.wipe(t, true);
                Ok(())
            }
            Some(Holder::Undo(_)) => {
                self.charge_work(unit)?;
                self.peel(t)
            }
            // A retired cell keeps shadowing the frames beneath it: a repeated `unset` removes the
            // binding the retire revealed instead of peeling the call prefix again (Case 64).
            Some(Holder::Retired) => {
                self.wipe(t, true);
                Ok(())
            }
            Some(Holder::Cell(i, inner)) => self.unset_frame_cell(i, t, unit, inner),
        }
    }

    /// A same-frame or cross-frame `unset` of the active cell of frame `i`.
    fn unset_frame_cell(&mut self, i: usize, t: &[u8], unit: u64, inner: bool) -> Result<(), Fail> {
        if inner {
            // §5.5.1 item 3: a same-frame `unset` wipes the value and keeps the shadow, unless the
            // call materialised a prefix binding for `target` before this `local`: then the cell is
            // retired and that binding becomes visible again, with no `Frame::Restore` entry peeled
            // (Case 61; an unread prefix reveals nothing, Case 63).
            if self.cell_revealed(i, t) {
                self.charge_work(unit)?;
                return self.retire(i, t);
            }
            // A local that owns its value and was read or written since reveals the pre-call
            // binding at once, while the frame keeps restoring it (Case 64).
            if self.cell_reveals_prefix(i, t) {
                self.charge_work(unit * 2)?;
                self.retire(i, t)?;
                return self.reveal_frame_slot(t);
            }
            self.wipe(t, false);
            return Ok(());
        }
        let peel = matches!(self.next_holder(t, Some(i)), Some(Holder::Undo(_)));
        self.charge_work(if peel { unit * 2 } else { unit })?;
        self.retire(i, t)?;
        if peel { self.peel(t)?; }
        Ok(())
    }

    /// `unset name[sub]`.
    #[inline(never)]
    fn unset_elem(&mut self, t: &[u8], sub: &[u8], explicit: bool) -> Result<(), Fail> {
        if matches!(sub, b"@" | b"*") {
            if let Some(p) = self.env.position(t) {
                drop(self.env.remove_at(p));
            }
            drop(self.arrays.arrays.remove(t));
            return Ok(());
        }
        let indexed = match self.arrays.arrays.get(t) {
            Some(ShellArray::Assoc(_)) => {
                let key = strip_key_quotes(sub);
                if let Some(ShellArray::Assoc(v)) = self.arrays.arrays.get_mut(t) {
                    if let Ok(p) = v.binary_search_by(|(k, _)| k.as_slice().cmp(key)) {
                        drop(v.remove(p));
                    }
                }
                return Ok(());
            }
            Some(_) => true,
            None => false,
        };
        if !indexed {
            if self.env.get(t).is_some() || (explicit && self.arrays.has_attr(t, VarAttrs::DECLARED)) {
                return self.diag(&[b"unset: ", t, b": not an array variable"], 1);
            }
            return Ok(());
        }
        if matches!(sub.first(), Some(b'\'' | b'"')) {
            return self.diag(&[b"unset: ", sub, b": not a valid identifier"], 1);
        }
        let i = if !sub.is_empty() && sub.iter().all(u8::is_ascii_digit) {
            sub.iter().fold(0i64, |v, &b| v.saturating_mul(10).saturating_add(i64::from(b - b'0')))
        } else {
            crate::num::f64_trunc(self.eval_arith_str(sub).unwrap_or(0.0)) as i64
        };
        let max = self.arrays.arrays.get(t).and_then(ShellArray::max_index);
        let idx = if i >= 0 { Some(i as u64).filter(|&v| v <= MAX_SAFE_INT) } else { index_from_end(max, i) };
        let Some(idx) = idx else {
            let (line, n) = (super::super::expand::number(i64::from(self.current_line.max(1))), super::super::expand::number(i));
            return self.diag(&[b"line ", line.bytes(), b": unset: [", n.bytes(), b"]: bad array subscript"], 1);
        };
        if let Some(ShellArray::Indexed(v)) = self.arrays.arrays.get_mut(t) {
            if let Ok(p) = v.binary_search_by_key(&idx, |(k, _)| *k) {
                drop(v.remove(p));
            }
        }
        Ok(())
    }

    /// One variable-mode or default-mode operand.
    #[inline(never)]
    fn unset_operand(&mut self, a: &[u8], explicit: bool, nself: bool) -> Result<(), Fail> {
        let (base, sub) = match split_sub(a) {
            Some((b, s)) => (b, Some(s)),
            None => (a, None),
        };
        if !identifier(base) {
            return self.diag(&[b"unset: `", a, b"': not a valid identifier"], 1);
        }
        if !explicit && sub.is_none() && !self.unset_known(base) {
            drop(self.vm.functions.remove(base));
            return Ok(());
        }
        // §5.5.1: a circular chain unsets `a` itself; a chain end that is not a name (an element
        // target such as `arr[2]`) leaves the reference and its target untouched.
        let t = if nself {
            bytes_in(base, &self.live)?
        } else {
            match self.ref_chain(base)? {
                Some(e) if identifier(&e) => e,
                Some(_) => return Ok(()),
                None => bytes_in(base, &self.live)?,
            }
        };
        if self.is_readonly(&t) {
            return self.diag(&[b"unset: ", &t, b": cannot unset: readonly variable"], 1);
        }
        if let Some(s) = sub {
            return self.unset_elem(&t, s, explicit);
        }
        self.unset_var(&t)?;
        if nself {
            self.arrays.clear_attr(&t, VarAttrs::NAMEREF | VarAttrs::INERT_NAMEREF);
        }
        Ok(())
    }

    /// The `unset` builtin: `-v`/`-f`/`-n` words switch mode for the operands that follow.
    pub(super) fn exec_unset(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        let (mut mode, mut nself, mut sticky) = (0u8, false, 0);
        for arg in args {
            let a = arg.as_slice();
            self.last_exit = 0;
            if a.len() > 1 && a[0] == b'-' && a[1..].iter().all(|c| matches!(c, b'v' | b'f' | b'n')) {
                let f = a.contains(&b'f');
                if f && a.len() > 2 && a[1..].iter().any(|&c| c != b'f') {
                    return self.diag(&[b"unset: cannot simultaneously unset a function and a variable"], 1);
                }
                mode = if f { 2 } else { 1 };
                nself = nself && f || a.contains(&b'n');
            } else if mode == 2 {
                drop(self.vm.functions.remove(a));
            } else {
                self.unset_operand(a, mode == 1, nself)?;
            }
            sticky |= i32::from(self.last_exit != 0);
        }
        self.last_exit = sticky;
        Ok(())
    }
}
