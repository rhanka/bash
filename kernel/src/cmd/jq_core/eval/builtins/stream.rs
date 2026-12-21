//! Stream and key-projection builtins: *_by, first, last, nth, limit, range (JQB PR 1).
use super::super::super::json::message;
use super::super::super::query::{Args, Program};
use super::super::super::value::{Value, Values};
use super::super::{Eval, Meter, QueryFail, DONE};
use super::{arg_at, Builtin};
use crate::mem::KVec;

fn nth_idx(values: &Values, mut v: Value) -> Option<usize> {
    let mut hops = 0usize;
    loop {
        match v {
            Value::Num(x) if x.is_finite() && x >= 0.0 && x == crate::num::f64_trunc(x) => return Some(x as usize),
            Value::Text(t) => return values.index_key(t).map(|i| i as usize),
            Value::Array(id) if values.array(id).len() == 1 && hops < 256 => {
                hops += 1;
                v = *values.array(id).first()?;
            }
            _ => return None,
        }
    }
}

impl Eval {
    #[inline(never)]
    pub(super) fn by_op(&mut self, b: Builtin, args: Args, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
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

    #[inline(never)]
    pub(super) fn first_last(&mut self, b: Builtin, args: Args, prog: &Program,
        values: &Values, _meter: &mut Meter) -> Result<(), QueryFail> {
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

    #[inline(never)]
    pub(super) fn nth_limit(&mut self, b: Builtin, args: Args, prog: &Program,
        values: &Values, meter: &mut Meter) -> Result<(), QueryFail> {
        if self.current.phase == 0 {
            let Some(n_node) = arg_at(prog, args, 0) else { return self.emit(Value::Null) };
            return self.spawn(n_node, self.current.input);
        }
        let msg: &[u8] = if b == Builtin::Nth {
            b"nth doesn't support negative indices"
        } else { b"limit doesn't support negative count" };
        if self.current.phase == 1 {
            for j in 0..self.last_len() {
                let Some(arg) = self.last(j) else { continue };
                let n = self.to_num(values, arg, meter)?;
                if n < 0.0 { return Err(message(values.budget(), &[msg])); }
                if b == Builtin::Nth && args.len == 1 {
                    let v = match (self.current.input, nth_idx(values, arg)) {
                        (Value::Array(id), Some(i)) => values.array(id).get(i).copied().unwrap_or(Value::Null),
                        _ => Value::Null,
                    };
                    self.check_slot(self.current.acc.len(), meter)?;
                    self.acc(v)?;
                }
            }
            if (b == Builtin::Nth && args.len == 1) || self.last_len() == 0 {
                self.phase(DONE);
                return Ok(());
            }
            let Some(gen) = arg_at(prog, args, 1) else { self.phase(DONE); return Ok(()) };
            return self.spawn(gen, self.current.input);
        }
        for j in 0..self.len(0) {
            let Some(arg) = self.get(0, j) else { continue };
            let n = self.to_num(values, arg, meter)?;
            if n.is_nan() { continue; }
            if b == Builtin::Nth {
                if self.last_len() == 0 { continue; }
                let v = match nth_idx(values, arg) {
                    Some(i) => match self.last(i) { Some(x) => x, None => continue },
                    None => Value::Null,
                };
                self.check_slot(self.current.acc.len(), meter)?;
                self.acc(v)?;
            } else {
                let m = if n.is_finite() { crate::num::f64_trunc(n) as usize } else { usize::MAX };
                for k in 0..m.min(self.last_len()) {
                    if let Some(v) = self.last(k) { self.check_slot(self.current.acc.len(), meter)?; self.acc(v)?; }
                }
            }
        }
        self.phase(DONE);
        Ok(())
    }

    #[inline(never)]
    pub(super) fn range_op(&mut self, args: Args, prog: &Program,
        values: &Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let nargs = (args.len as usize).min(3);
        let p = self.current.phase as usize;
        if p < nargs {
            if let Some(node) = arg_at(prog, args, p) { return self.spawn(node, self.current.input); }
        }
        if nargs == 0 { self.phase(DONE); return Ok(()); }
        let (mut a, mut b, mut c) = (
            KVec::new_in(values.budget()), KVec::new_in(values.budget()), KVec::new_in(values.budget()),
        );
        for w in 0..nargs {
            let dst = match w { 0 => &mut a, 1 => &mut b, _ => &mut c };
            for j in 0..self.len(w) {
                if let Some(v) = self.get(w, j) { dst.try_push(self.to_num(values, v, meter)?)?; }
            }
        }
        let (fs, ts, ss) = match nargs {
            1 => (&[0.0][..], a.as_slice(), &[1.0][..]),
            2 => (a.as_slice(), b.as_slice(), &[1.0][..]),
            _ => (a.as_slice(), b.as_slice(), c.as_slice()),
        };
        for &from in fs {
            for &to in ts {
                for &step in ss {
                    if step == 0.0 || !from.is_finite() || !to.is_finite() || !step.is_finite() { continue; }
                    let mut cur = from;
                    while (step > 0.0 && cur < to) || (step < 0.0 && cur > to) {
                        meter.iteration()?;
                        self.check_slot(self.current.acc.len(), meter)?;
                        self.acc(Value::Num(cur))?;
                        cur += step;
                        if !cur.is_finite() { break; }
                    }
                }
            }
        }
        self.phase(DONE);
        Ok(())
    }
}
