//! `unset` (L6a-2, §5.5): variable-first target, `-v`/`-f`/`-n`, element subscripts,
//! cross-frame cell retire and prefix temp-env peel.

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
                Frame::SubshellEnd(_) | Frame::StageEnd(_) | Frame::SubstEnd(_) => break,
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
}
