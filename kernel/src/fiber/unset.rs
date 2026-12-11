//! `unset` (L6a-2, §5.5): variable-first target, `-v`/`-f`/`-n`, element subscripts,
//! cross-frame cell retire and prefix temp-env peel.
use super::array::{index_from_end, MAX_SAFE_INT};
use super::scope::SavedCell;
use super::*;

/// First scope entry binding a name: `(frame, is_function_cell, in_innermost_function)`.
type Holder = Option<(usize, bool, bool)>;

impl Fiber {
    fn unset_holder(&self, name: &[u8]) -> Holder {
        let mut seen = false;
        for (i, f) in self.vm.frames.iter().enumerate().rev() {
            match f {
                Frame::Func(fr) => {
                    if fr.cells.get(name).is_some_and(|c| !c.fully_unset) {
                        return Some((i, true, !seen));
                    }
                    seen = true;
                }
                Frame::Restore { undo, .. } if undo.position(name).is_some() => return Some((i, false, false)),
                Frame::SubshellEnd(_) | Frame::StageEnd(_) | Frame::SubstEnd(_) | Frame::ScriptEnd(_) => break,
                _ => {}
            }
        }
        None
    }

    fn wipe(&mut self, t: &[u8], declared: bool) {
        if let Some(p) = self.env.position(t) {
            drop(self.env.remove_at(p));
        }
        drop(self.arrays.arrays.remove(t));
        self.arrays.clear_attr(t, VarAttrs::EXPORTED | if declared { VarAttrs::DECLARED } else { 0 });
    }

    /// Retires a caller's cell (tombstone) and/or peels the prefix temp-env entry of `t`.
    #[inline(never)]
    fn unset_var(&mut self, t: &[u8]) -> Result<(), Fail> {
        match self.unset_holder(t) {
            None => self.wipe(t, true),
            Some((_, true, true)) => self.wipe(t, false),
            Some((i, true, false)) => {
                self.charge_work(1 + Self::name_work(t.len(), self.env.len(), 3) as u64)?;
                let Frame::Func(fr) = &mut self.vm.frames[i] else { return Ok(()) };
                let Some(pos) = fr.cells.position(t) else { return Ok(()) };
                let name = fr.cells.entry(pos).map(|(n, _)| n.clone());
                let tomb = SavedCell { scalar: None, array: None, restore_credit: Credit::new(&self.live), was_exported: false, was_global_declared: false, fully_unset: true };
                let old = fr.cells.replace_at(pos, tomb);
                let mut err = None;
                if let Some(n) = name {
                    reserve_scope(|| self.restore_cell(&n, old, true, &mut err));
                }
                if let Some(e) = err {
                    return Err(Fail::Mem(e));
                }
                if matches!(self.unset_holder(t), Some((_, false, _))) {
                    self.peel(t)?;
                }
            }
            Some(_) => self.peel(t)?,
        }
        Ok(())
    }

    fn peel(&mut self, t: &[u8]) -> Result<(), Fail> {
        self.charge_work(1 + Self::name_work(t.len(), self.env.len(), 3) as u64)?;
        let mut hit = None;
        for f in self.vm.frames.iter_mut().rev() {
            match f {
                Frame::Restore { undo, .. } => if let Some(p) = undo.position(t) { hit = Some(undo.remove_at(p)); break; },
                Frame::SubshellEnd(_) | Frame::StageEnd(_) | Frame::SubstEnd(_) | Frame::ScriptEnd(_) => break,
                _ => {}
            }
        }
        let mut err = None;
        if let Some((n, prev)) = hit {
            self.restore_env_slot(&n, prev, &mut err);
        }
        err.map_or(Ok(()), |e| Err(Fail::Mem(e)))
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
        let known = self.env.get(base).is_some()
            || self.arrays.arrays.contains_key(base)
            || self.arrays.has_attr(base, VarAttrs::DECLARED | VarAttrs::NAMEREF)
            || self.unset_holder(base).is_some();
        if !explicit && sub.is_none() && !known {
            drop(self.vm.functions.remove(base));
            return Ok(());
        }
        let mut t = if nself { bytes_in(base, &self.live)? } else { match self.ref_end(base)? { Some(e) => e, None => return Ok(()) } };
        if !identifier(&t) {
            t = bytes_in(base, &self.live)?;
        }
        if self.is_readonly(&t) {
            return self.diag(&[b"unset: ", &t, b": cannot unset: readonly variable"], 1);
        }
        if let Some(s) = sub {
            return self.unset_elem(&t, s, explicit);
        }
        if nself {
            self.arrays.clear_attr(&t, VarAttrs::NAMEREF | VarAttrs::INERT_NAMEREF);
        }
        self.unset_var(&t)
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
