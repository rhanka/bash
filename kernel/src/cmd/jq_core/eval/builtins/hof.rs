//! Higher-order builtins: map, map_values, with_entries, any, all (JQB PR 1).
use super::super::super::query::{Args, Program};
use super::super::super::value::{ArrayId, ObjectId, Value, Values};
use super::super::{truthy, Eval, Meter, QueryFail};
use super::{arg_at, Builtin};
use crate::mem::KVec;

impl Eval {
    pub(super) fn map_op(&mut self, b: Builtin, args: Args, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail>
    {
        let Some(f) = arg_at(prog, args, 0) else { return self.emit(Value::Null) };
        let input = self.current.input;
        if b == Builtin::MapValues && matches!(input, Value::Object(_)) {
            let Value::Object(oid) = input else { return self.emit(Value::Null) };
            if self.current.phase == 0 {
                self.current.mark = values.try_object()?.0 as usize;
                values.keys_view(oid, false, &mut self.keys, meter)?;
                let mut kl = KVec::new_in(&self.budget);
                for &k in self.keys.as_slice() { kl.try_push(Value::Text(k))?; }
                self.current.lists.try_push(kl)?;
                self.current.i = 0;
                self.phase(1);
            }
            if self.current.phase == 2 {
                if let (Some(Value::Text(kid)), Some(v)) = (self.get(0, self.current.i.saturating_sub(1)), self.last(0)) {
                    meter.member(false, 0)?;
                    values.try_set(ObjectId(self.current.mark as u32), kid, v)?;
                }
                self.cut(1);
                self.phase(1);
            }
            let at = self.current.i;
            let Some(Value::Text(kid)) = self.get(0, at) else {
                return self.emit(Value::Object(ObjectId(self.current.mark as u32)));
            };
            self.current.i = at + 1;
            return self.spawn(f, values.object_get(oid, kid).unwrap_or(Value::Null));
        }
        if self.current.phase == 0 {
            let src = if b == Builtin::WithEntries {
                if !matches!(input, Value::Object(_)) { return self.emit(Value::Null); }
                self.to_entries(values, input, meter)?
            } else { input };
            let Value::Array(aid) = src else { return self.emit(Value::Null) };
            self.current.cur = Value::Array(aid);
            self.current.mark = values.try_array()?.0 as usize;
            self.current.i = 0;
            self.phase(1);
        }
        if self.current.phase == 2 {
            let out = ArrayId(self.current.mark as u32);
            let mut n = values.array(out).len();
            for j in 0..self.last_len() {
                if let Some(v) = self.last(j) { meter.member(true, n)?; n += 1; values.try_push(out, v)?; }
            }
            self.cut(0);
            self.phase(1);
        }
        let Value::Array(aid) = self.current.cur else { return self.emit(Value::Null) };
        let at = self.current.i;
        let Some(&elem) = values.array(aid).get(at) else {
            let arr = Value::Array(ArrayId(self.current.mark as u32));
            let res = if b == Builtin::WithEntries { self.from_entries(values, arr, meter)? } else { arr };
            return self.emit(res);
        };
        self.current.i = at + 1;
        self.spawn(f, elem)
    }

    pub(super) fn any_all(&mut self, b: Builtin, args: Args, prog: &Program,
        values: &Values, meter: &mut Meter) -> Result<(), QueryFail>
    {
        let stop = b == Builtin::Any;
        let input = self.current.input;
        if args.len == 0 {
            let Value::Array(id) = input else { return self.emit(Value::Bool(!stop)) };
            for &v in values.array(id) {
                meter.iteration()?;
                if truthy(v) == stop { return self.emit(Value::Bool(stop)); }
            }
            return self.emit(Value::Bool(!stop));
        }
        if args.len == 1 {
            let Some(cond) = arg_at(prog, args, 0) else { return self.emit(Value::Bool(!stop)) };
            let Value::Array(id) = input else { return self.emit(Value::Bool(!stop)) };
            if self.current.phase == 2 {
                for j in 0..self.last_len() {
                    if self.last(j).is_some_and(|v| truthy(v) == stop) { return self.emit(Value::Bool(stop)); }
                }
                self.cut(0);
            }
            let at = self.current.i;
            let Some(&elem) = values.array(id).get(at) else { return self.emit(Value::Bool(!stop)) };
            self.current.i = at + 1;
            self.phase(1);
            return self.spawn(cond, elem);
        }
        let (Some(gen), Some(cond)) = (arg_at(prog, args, 0), arg_at(prog, args, 1))
            else { return self.emit(Value::Bool(!stop)) };
        self.current.swallow = if stop { 1 } else { 2 };
        if self.current.phase == 0 { return self.spawn(gen, input); }
        if self.current.phase == 3 {
            for j in 0..self.last_len() {
                if self.last(j).is_some_and(|v| truthy(v) == stop) { return self.emit(Value::Bool(stop)); }
            }
            self.cut(1);
        }
        let at = self.current.i;
        let Some(item) = self.get(0, at) else { return self.emit(Value::Bool(!stop)) };
        self.current.i = at + 1;
        self.phase(2);
        self.spawn(cond, item)
    }
}
