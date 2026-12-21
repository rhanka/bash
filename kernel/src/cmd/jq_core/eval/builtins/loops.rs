//! Loop combinators: until, while, repeat (JQB PR 3).
use super::super::super::query::{Args, Program};
use super::super::{truthy, Eval, Meter, QueryFail, DONE};
use super::{arg_at, Builtin};

impl Eval {
    #[inline(never)]
    pub(super) fn loop_op(&mut self, b: Builtin, args: Args, prog: &Program,
        meter: &mut Meter) -> Result<(), QueryFail> {
        let is_until = b == Builtin::Until;
        let (Some(cond), Some(update)) = (arg_at(prog, args, 0), arg_at(prog, args, 1))
            else { self.phase(DONE); return Ok(()) };
        if self.current.phase == 0 {
            self.current.cur = self.current.input;
            meter.iteration()?;
            return self.spawn(cond, self.current.cur);
        }
        if self.current.phase == 1 {
            let ok = (0..self.last_len()).any(|j| self.last(j).is_some_and(truthy));
            self.cut(0);
            if is_until && ok { return self.emit(self.current.cur); }
            if !is_until && !ok { self.phase(DONE); return Ok(()); }
            if !is_until {
                self.check_slot(self.current.acc.len(), meter)?;
                self.acc(self.current.cur)?;
            }
            return self.spawn(update, self.current.cur);
        }
        let Some(next) = self.last(0) else {
            if is_until {
                self.check_slot(self.current.acc.len(), meter)?;
                self.acc(self.current.cur)?;
            }
            self.phase(DONE);
            return Ok(());
        };
        self.cut(0);
        self.current.cur = next;
        meter.iteration()?;
        self.phase(0);
        self.spawn(cond, next)
    }

    #[inline(never)]
    pub(super) fn repeat_op(&mut self, args: Args, prog: &Program,
        meter: &mut Meter) -> Result<(), QueryFail> {
        let Some(f) = arg_at(prog, args, 0) else { self.phase(DONE); return Ok(()) };
        if self.current.phase == 0 {
            self.current.cur = self.current.input;
        } else {
            let Some(next) = self.last(0) else { self.phase(DONE); return Ok(()) };
            self.cut(0);
            self.current.cur = next;
        }
        meter.iteration()?;
        self.check_slot(self.current.acc.len(), meter)?;
        self.acc(self.current.cur)?;
        self.phase(0);
        self.spawn(f, self.current.cur)
    }
}
