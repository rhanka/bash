//! `EXIT` and `ERR` trap firing and `ProgEnd(Trap)` lifecycle (L5-7, §4.3, §5.8.5).
use super::array::I_SOURCE_DEPTH;
use super::trap::{ERR_FIRED, RUN_ERR, RUN_EXIT, SIG_ERR, SIG_EXIT};
use super::*;

pub(super) const TRAP_ACTIVE: u8 = 1;
pub(super) const TRAP_ERR: u8 = 2;
pub(super) const TRAP_ERREXIT: u8 = 4;
pub(super) const TRAP_UNWIND: u8 = 8;

/// Marks a `ProgEnd(Trap)` frame as unwound so `end_program` skips restore and `errexit`.
#[inline(never)]
pub(super) fn mark_trap_unwind(frame: &mut Frame) {
    if let Frame::ProgEnd(pe) = frame {
        if let super::program::ProgKind::Trap { flags, .. } = &mut pe.kind { *flags |= TRAP_UNWIND; }
    }
}

impl Fiber {
    #[inline(never)]
    pub(super) fn fire_top_exit(&mut self) -> Result<(), Fail> {
        self.vm.exit_script = false;
        self.unwind_scopes(self.last_exit);
        self.fire_trap(false, false)?;
        self.vm.switched = false;
        Ok(())
    }

    /// Fires the active `EXIT` (`!is_err`) or `ERR` (`is_err`) handler via `parse_and_enter`.
    #[inline(never)]
    pub(super) fn fire_trap(&mut self, is_err: bool, errexit: bool) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[I_SOURCE_DEPTH];
        if self.vm.source_depth >= cap { return Err(Fail::EvalDepth { trap: true, cap }); }
        let (sig, bit) = if is_err { (SIG_ERR, RUN_ERR | ERR_FIRED) } else { (SIG_EXIT, RUN_EXIT) };
        let Some(src) = self.traps.take_fire(sig, bit, &self.live)? else { return Ok(()); };
        let saved_exit = self.last_exit;
        self.update_status()?;
        let tflags = TRAP_ACTIVE | if is_err { TRAP_ERR } else { 0 } | if errexit { TRAP_ERREXIT } else { 0 };
        let before = self.vm.source_depth;
        let res = self.parse_and_enter_kind(src, b"trap", None, None, tflags, saved_exit);
        if res.is_err() {
            if is_err { self.traps.clear_bit(RUN_ERR); }
            return res;
        }
        if self.vm.source_depth == before {
            return self.finish_trap_prog(tflags, saved_exit);
        }
        Ok(())
    }

    /// Completes a `ProgEnd(Trap)` frame: clears `RUN_ERR`, restores `saved_exit` unless unwinding.
    #[inline(never)]
    pub(super) fn finish_trap_prog(&mut self, flags: u8, saved_exit: i32) -> Result<(), Fail> {
        if flags & TRAP_ERR != 0 { self.traps.clear_bit(RUN_ERR); }
        if flags & TRAP_UNWIND == 0 {
            self.last_exit = saved_exit;
            let _ = self.update_status();
            if flags & TRAP_ERREXIT != 0 { self.trigger_errexit()?; }
        }
        Ok(())
    }
}
