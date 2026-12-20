//! Stream and key-projection builtins: *_by, first, last, nth, limit, range (JQB PR 1).
use super::super::super::json::message;
use super::super::super::query::{Args, Program};
use super::super::super::value::{Value, Values};
use super::super::{Eval, Meter, QueryFail, DONE};
use super::{arg_at, Builtin};
use crate::mem::KVec;

impl Eval {
    pub(super) fn by_op(&mut self, b: Builtin, args: Args, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail>
    {
        let Some(f) = arg_at(prog, args, 0) else { return self.emit(Value::Null) };
        let Value::Array(aid) = self.current.input else { return self.emit(Value::Null) };
        if self.current.phase == 2 {
            let k = self.last(0).unwrap_or(Value::Null);
            self.check_slot(self.current.acc.len(), meter)?;
            self.acc(k)?;
            self.cut(0);
        }
        let at = self.current.i;
        let Some(&elem) = values.array(aid).get(at) else {
            let mut ks = KVec::new_in(values.budget());
            ks.try_extend_from_slice(self.current.acc.as_slice())?;
            self.current.acc.clear();
            let v = self.finish_by(b, aid, ks.as_slice(), values, meter)?;
            return self.emit(v);
        };
        self.current.i = at + 1;
        self.phase(1);
        self.spawn(f, elem)
    }

    pub(super) fn first_last(&mut self, b: Builtin, args: Args, prog: &Program,
        values: &Values, _meter: &mut Meter) -> Result<(), QueryFail>
    {
        if args.len == 0 {
            let Value::Array(id) = self.current.input else { return self.emit(Value::Null) };
            let arr = values.array(id);
            let v = if b == Builtin::First { arr.first() } else { arr.last() };
            return self.emit(v.copied().unwrap_or(Value::Null));
        }
        if self.current.phase == 0 {
            let Some(gen) = arg_at(prog, args, 0) else { return self.emit(Value::Null) };
            return self.spawn(gen, self.current.input);
        }
        let v = if b == Builtin::First { self.last(0) } else { self.last_len().checked_sub(1).and_then(|i| self.last(i)) };
        if let Some(val) = v { self.emit(val)?; } else { self.phase(DONE); }
        Ok(())
    }

    pub(super) fn nth_limit(&mut self, b: Builtin, args: Args, prog: &Program,
        values: &Values, meter: &mut Meter) -> Result<(), QueryFail>
    {
        if self.current.phase == 0 {
            let Some(n_node) = arg_at(prog, args, 0) else { return self.emit(Value::Null) };
            return self.spawn(n_node, self.current.input);
        }
        if self.current.phase == 1 {
            let n = match self.last(0) { Some(Value::Num(x)) => x, _ => 0.0 };
            if n < 0.0 {
                let msg: &[u8] = if b == Builtin::Nth {
                    b"nth doesn't support negative indices"
                } else { b"limit doesn't support negative count" };
                return Err(message(values.budget(), &[msg]));
            }
            let idx = if n.is_finite() { crate::num::f64_trunc(n) as usize } else { usize::MAX };
            self.cut(0);
            if b == Builtin::Nth && args.len == 1 {
                let v = match self.current.input {
                    Value::Array(id) => values.array(id).get(idx).copied().unwrap_or(Value::Null),
                    _ => Value::Null,
                };
                return self.emit(v);
            }
            self.current.mark = idx;
            let Some(gen) = arg_at(prog, args, 1) else { self.phase(DONE); return Ok(()) };
            return self.spawn(gen, self.current.input);
        }
        let m = self.current.mark;
        if b == Builtin::Nth {
            if let Some(v) = self.last(m) { self.emit(v)?; } else { self.phase(DONE); }
        } else {
            for j in 0..m.min(self.last_len()) {
                if let Some(v) = self.last(j) { self.check_slot(self.current.acc.len(), meter)?; self.acc(v)?; }
            }
            self.phase(DONE);
        }
        Ok(())
    }

    pub(super) fn range_op(&mut self, args: Args, prog: &Program,
        _values: &Values, meter: &mut Meter) -> Result<(), QueryFail>
    {
        let p = self.current.phase as usize;
        if p < args.len as usize {
            if let Some(node) = arg_at(prog, args, p) { return self.spawn(node, self.current.input); }
        }
        let num = |w: usize, def: f64| match self.get(w, 0) { Some(Value::Num(x)) => x, _ => def };
        let (from, to, step) = match args.len {
            1 => (0.0, num(0, 0.0), 1.0),
            2 => (num(0, 0.0), num(1, 0.0), 1.0),
            3 => (num(0, 0.0), num(1, 0.0), num(2, 0.0)),
            _ => (0.0, 0.0, 0.0),
        };
        if step == 0.0 || !from.is_finite() || !to.is_finite() || !step.is_finite() {
            self.phase(DONE);
            return Ok(());
        }
        let mut cur = from;
        while (step > 0.0 && cur < to) || (step < 0.0 && cur > to) {
            meter.iteration()?;
            self.check_slot(self.current.acc.len(), meter)?;
            self.acc(Value::Num(cur))?;
            cur += step;
            if !cur.is_finite() { break; }
        }
        self.phase(DONE);
        Ok(())
    }
}
