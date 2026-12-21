//! Iterative bottom-up `walk(f)` matching just-bash 3.6.0 (JQB PR 3).
use super::super::super::query::{Args, Program};
use super::super::super::value::{Value, Values};
use super::super::update::Step;
use super::super::{Eval, Meter, QueryFail};
use super::arg_at;

fn put_at(out: Value, key: Value, val: Value, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
    match (out, key) {
        (Value::Array(aid), _) => {
            meter.member(true, values.array(aid).len())?;
            values.try_push(aid, val)?;
        }
        (Value::Object(oid), Value::Text(k)) => {
            meter.member(false, 0)?;
            values.try_set(oid, k, val)?;
        }
        _ => {}
    }
    Ok(())
}

impl Eval {
    #[inline(never)]
    pub(super) fn walk_op(&mut self, args: Args, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let Some(f) = arg_at(prog, args, 0) else { return self.emit(self.current.input) };
        if self.current.phase == 0 {
            let inp = self.current.input;
            let out = match inp {
                Value::Array(_) => Value::Array(values.try_array()?),
                Value::Object(_) => Value::Object(values.try_object()?),
                _ => { self.phase(2); return self.spawn(f, inp); }
            };
            let mut st = Step::raw(inp, None, 0);
            st.output = out;
            self.current.path.try_push(st)?;
            self.phase(1);
        }
        if self.current.phase == 2 {
            let fin = self.current.path.pop();
            let has_out = self.last_len() > 0;
            let res = self.last(0).unwrap_or(self.current.cur);
            self.cut(0);
            if let Some(parent) = self.current.path.as_mut_slice().last_mut() {
                put_at(parent.output, fin.and_then(|s| s.key).unwrap_or(Value::Null), res, values, meter)?;
                self.phase(1);
            } else {
                return self.emit(if has_out { res } else { Value::Null });
            }
        }
        if self.current.phase == 3 {
            return self.emit(self.last(0).unwrap_or(Value::Null));
        }
        if self.current.phase == 4 {
            self.cut(0);
            self.phase(1);
        }
        loop {
            let Some(top) = self.current.path.as_mut_slice().last_mut() else {
                return self.emit(Value::Null);
            };
            let next = match top.source {
                Value::Array(id) => values.array(id).get(top.pos as usize).copied()
                    .map(|v| (Value::Num(top.pos as f64), v, top.pos + 1)),
                Value::Object(id) => values.next_key(id, top.pos)
                    .and_then(|(k, a)| Some((Value::Text(k), values.object_get(id, k)?, a))),
                _ => None,
            };
            let Some((key, child, after)) = next else {
                self.current.cur = top.output;
                self.phase(1);
                return self.spawn(f, self.current.cur);
            };
            top.pos = after;
            meter.iteration()?;
            if matches!(child, Value::Array(_) | Value::Object(_)) {
                meter.depth(self.current.path.len() as u64 + 1)?;
                let mut st = Step::raw(child, Some(key), 0);
                st.output = if matches!(child, Value::Array(_)) {
                    Value::Array(values.try_array()?)
                } else { Value::Object(values.try_object()?) };
                self.current.path.try_push(st)?;
            } else {
                put_at(top.output, key, child, values, meter)?;
                self.phase(3);
                return self.spawn(f, child);
            }
        }
    }
}
