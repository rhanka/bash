//! Dynamic `recurse/1/2`, `paths/0/1`, and `leaf_paths` walks (JQB PR 1).
use super::super::super::query::{Args, Program};
use super::super::super::value::{Value, Values};
use super::super::update::Step;
use super::super::{truthy, Eval, Meter, QueryFail, DONE};
use super::{arg_at, Builtin};
use crate::mem::KVec;

impl Eval {
    #[inline(never)]
    pub(super) fn recurse_op(&mut self, args: Args, prog: &Program,
        _values: &Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let Some(f) = arg_at(prog, args, 0) else { self.phase(DONE); return Ok(()) };
        let cond = arg_at(prog, args, 1);
        if self.current.phase == 0 {
            let mut stk = KVec::new_in(&self.budget);
            stk.try_push(self.current.input)?;
            self.current.lists.try_push(stk)?;
            self.phase(1);
        }
        let push_rev = |eval: &mut Eval| -> Result<(), QueryFail> {
            if let Some(res) = eval.current.lists.pop() {
                if let Some(stk) = eval.current.lists.as_mut_slice().first_mut() {
                    for &v in res.as_slice().iter().rev() { stk.try_push(v)?; }
                }
            }
            Ok(())
        };
        loop {
            match self.current.phase {
                1 => {
                    let next = self.current.lists.as_mut_slice().first_mut().and_then(KVec::pop);
                    let Some(v) = next else { self.phase(DONE); return Ok(()) };
                    meter.iteration()?;
                    self.current.cur = v;
                    if let Some(c) = cond {
                        self.phase(1);
                        return self.spawn(c, v);
                    }
                    if v == Value::Null { continue; }
                    self.check_slot(self.current.acc.len(), meter)?;
                    self.acc(v)?;
                    self.phase(2);
                    return self.spawn(f, v);
                }
                2 => {
                    let ok = self.last(0).is_some_and(truthy);
                    self.cut(1);
                    if !ok { self.phase(1); continue; }
                    let v = self.current.cur;
                    self.check_slot(self.current.acc.len(), meter)?;
                    self.acc(v)?;
                    self.phase(2);
                    return self.spawn(f, v);
                }
                _ => {
                    push_rev(self)?;
                    self.phase(1);
                }
            }
        }
    }

    fn push_path(&mut self, values: &mut Values, extra: Option<Value>, meter: &mut Meter)
        -> Result<Value, QueryFail>
    {
        let arr = values.try_array()?;
        let mut n = 0usize;
        for step in self.current.path.as_slice() {
            if let Some(k) = step.key {
                meter.member(true, n)?;
                n += 1;
                values.try_push(arr, k)?;
            }
        }
        if let Some(k) = extra {
            meter.member(true, n)?;
            values.try_push(arr, k)?;
        }
        Ok(Value::Array(arr))
    }

    #[inline(never)]
    pub(super) fn paths_op(&mut self, b: Builtin, args: Args, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let filter = if b == Builtin::Paths { arg_at(prog, args, 0) } else { None };
        let leaf_only = b == Builtin::LeafPaths;
        if self.current.phase == 0 {
            let input = self.current.input;
            if matches!(input, Value::Array(_) | Value::Object(_)) {
                self.current.path.try_push(Step::raw(input, None, 0))?;
                self.phase(1);
            } else if leaf_only {
                let empty = values.try_array()?;
                return self.emit(Value::Array(empty));
            } else {
                self.phase(DONE);
                return Ok(());
            }
        }
        if self.current.phase == 2 {
            let ok = self.last(0).is_some_and(truthy);
            self.cut(0);
            if ok {
                self.check_slot(self.current.acc.len(), meter)?;
                self.acc(self.current.cur)?;
            }
            self.phase(1);
        }
        loop {
            let Some(top) = self.current.path.as_mut_slice().last_mut() else {
                self.phase(DONE);
                return Ok(());
            };
            let pos = top.pos;
            let next = match top.source {
                Value::Array(id) => values.array(id).get(pos as usize).copied()
                    .map(|v| (Value::Num(pos as f64), v, pos + 1)),
                Value::Object(id) => values.next_key(id, pos).and_then(|(k, after)| {
                    Some((Value::Text(k), values.object_get(id, k)?, after))
                }),
                _ => None,
            };
            let Some((key, child, after)) = next else {
                self.current.path.pop();
                continue;
            };
            top.pos = after;
            meter.iteration()?;
            let is_container = matches!(child, Value::Array(_) | Value::Object(_));
            if is_container {
                meter.depth(self.current.path.len() as u64 + 1)?;
                self.current.path.try_push(Step::raw(child, Some(key), 0))?;
            }
            if leaf_only && is_container { continue; }
            let extra = if is_container { None } else { Some(key) };
            let path_val = self.push_path(values, extra, meter)?;
            if let Some(f) = filter {
                self.current.cur = path_val;
                return self.spawn(f, child);
            }
            self.check_slot(self.current.acc.len(), meter)?;
            self.acc(path_val)?;
        }
    }
}
