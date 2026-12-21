//! Control and collection builtins: IN, INDEX, isempty, isvalid, skip (JQB PR 3).
use super::super::super::json::message;
use super::super::super::query::{Args, Program};
use super::super::super::value::{ObjectId, Value, Values};
use super::super::{Eval, Meter, QueryFail, DONE};
use super::{arg_at, Builtin};

impl Eval {
    #[inline(never)]
    pub(super) fn in_stream_op(&mut self, args: Args, prog: &Program,
        values: &Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let input = self.current.input;
        if args.len == 0 { return self.emit(Value::Bool(false)); }
        if args.len == 1 {
            if self.current.phase == 0 {
                let Some(s) = arg_at(prog, args, 0) else { return self.emit(Value::Bool(false)) };
                return self.spawn(s, input);
            }
            for j in 0..self.last_len() {
                meter.iteration()?;
                if let Some(v) = self.last(j) {
                    if self.equal(values, input, v, meter)? { return self.emit(Value::Bool(true)); }
                }
            }
            return self.emit(Value::Bool(false));
        }
        if self.current.phase == 0 {
            let Some(src) = arg_at(prog, args, 0) else { return self.emit(Value::Bool(false)) };
            return self.spawn(src, input);
        }
        if self.current.phase == 1 {
            if self.len(0) == 0 { return self.emit(Value::Bool(false)); }
            let Some(s) = arg_at(prog, args, 1) else { return self.emit(Value::Bool(false)) };
            return self.spawn(s, input);
        }
        for i in 0..self.len(0) {
            let Some(a) = self.get(0, i) else { continue };
            for j in 0..self.last_len() {
                meter.iteration()?;
                if let Some(b) = self.last(j) {
                    if self.equal(values, a, b, meter)? { return self.emit(Value::Bool(true)); }
                }
            }
        }
        self.emit(Value::Bool(false))
    }

    #[inline(never)]
    pub(super) fn index_op(&mut self, args: Args, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let input = self.current.input;
        if args.len == 0 { return self.emit(Value::Object(values.try_object()?)); }
        if args.len == 1 {
            if self.current.phase == 0 {
                let Some(s) = arg_at(prog, args, 0) else { return self.emit(Value::Object(values.try_object()?)) };
                return self.spawn(s, input);
            }
            let out = values.try_object()?;
            for j in 0..self.last_len() {
                if let Some(kv) = self.last(j) {
                    let kid = self.js_string(values, kv, meter)?;
                    meter.member(false, 0)?;
                    values.try_set(out, kid, kv)?;
                }
            }
            return self.emit(Value::Object(out));
        }
        let (Some(stream), Some(key_expr)) = (arg_at(prog, args, 0), arg_at(prog, args, 1))
            else { return self.emit(Value::Object(values.try_object()?)) };
        if self.current.phase == 0 { return self.spawn(stream, input); }
        if self.current.phase == 1 {
            self.current.mark = values.try_object()?.0 as usize;
            self.current.i = 0;
        } else {
            if let (Some(item), Some(kv)) = (self.get(0, self.current.i.saturating_sub(1)), self.last(0)) {
                let kid = self.js_string(values, kv, meter)?;
                meter.member(false, 0)?;
                values.try_set(ObjectId(self.current.mark as u32), kid, item)?;
            }
            self.cut(1);
        }
        let at = self.current.i;
        let Some(item) = self.get(0, at) else {
            return self.emit(Value::Object(ObjectId(self.current.mark as u32)));
        };
        self.current.i = at + 1;
        self.phase(1);
        self.spawn(key_expr, item)
    }

    #[inline(never)]
    pub(super) fn check_op(&mut self, b: Builtin, args: Args, prog: &Program) -> Result<(), QueryFail> {
        let is_empty = b == Builtin::IsEmpty;
        if self.current.phase == 0 {
            let Some(expr) = arg_at(prog, args, 0) else { return self.emit(Value::Bool(is_empty)) };
            self.current.swallow = if is_empty { 2 } else { 1 };
            return self.spawn(expr, self.current.input);
        }
        self.emit(Value::Bool((self.last_len() > 0) != is_empty))
    }

    #[inline(never)]
    pub(super) fn skip_op(&mut self, args: Args, prog: &Program,
        values: &Values, meter: &mut Meter) -> Result<(), QueryFail> {
        if args.len < 2 { self.phase(DONE); return Ok(()); }
        if self.current.phase == 0 {
            let Some(n_node) = arg_at(prog, args, 0) else { self.phase(DONE); return Ok(()) };
            return self.spawn(n_node, self.current.input);
        }
        if self.current.phase == 1 {
            for j in 0..self.last_len() {
                if let Some(arg) = self.last(j) {
                    if self.to_num(values, arg, meter)? < 0.0 {
                        return Err(message(values.budget(), &[b"skip doesn't support negative count"]));
                    }
                }
            }
            if self.last_len() == 0 { self.phase(DONE); return Ok(()); }
            let Some(gen) = arg_at(prog, args, 1) else { self.phase(DONE); return Ok(()) };
            return self.spawn(gen, self.current.input);
        }
        for j in 0..self.len(0) {
            let Some(arg) = self.get(0, j) else { continue };
            let n = self.to_num(values, arg, meter)?;
            let start = if n.is_nan() || n <= 0.0 { 0 }
                else if n.is_finite() { crate::num::f64_trunc(n) as usize }
                else { self.last_len() };
            for k in start..self.last_len() {
                if let Some(v) = self.last(k) {
                    self.check_slot(self.current.acc.len(), meter)?;
                    self.acc(v)?;
                }
            }
        }
        self.phase(DONE);
        Ok(())
    }
}
