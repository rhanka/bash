//! `fromstream` builtin (JQB PR 5).
use super::super::super::json::message;
use super::super::super::query::{Args, Program};
use super::super::super::value::{Value, Values};
use super::super::{writable, Eval, Meter, QueryFail, DONE};
use super::arg_at;
use crate::mem::KVec;
use crate::num::f64_trunc;

fn array_idx(v: Value) -> Option<usize> {
    match v {
        Value::Num(n) if n.is_finite() && n >= 0.0 && n == f64_trunc(n) => Some(n as usize),
        _ => None,
    }
}

fn child_box(existing: Option<Value>, next_key: Option<Value>, values: &mut Values) -> Result<Option<(Value, bool)>, QueryFail> {
    match existing {
        Some(v @ (Value::Object(_) | Value::Array(_))) => Ok(Some((v, false))),
        Some(Value::Null | Value::Missing) | None => Ok(match next_key {
            Some(Value::Text(_)) => Some((Value::Object(values.try_object()?), true)),
            Some(nk) if array_idx(nk).is_some() => Some((Value::Array(values.try_array()?), true)),
            _ => None,
        }),
        Some(_) => Ok(None),
    }
}

impl Eval {
    #[inline(never)]
    fn set_stream_path(&mut self, root: &mut Value, keys: &[Value], val: Value, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let Some(&first) = keys.first() else { *root = val; return Ok(()); };
        if matches!(*root, Value::Null | Value::Missing) {
            *root = match first {
                Value::Text(_) => Value::Object(values.try_object()?),
                k if array_idx(k).is_some() => Value::Array(values.try_array()?),
                _ => return Ok(()),
            };
        }
        let mut cur = *root;
        for i in 0..keys.len() {
            let Some(&k) = keys.get(i) else { return Ok(()) };
            let (leaf, next_key) = (i + 1 == keys.len(), keys.get(i + 1).copied());
            match cur {
                Value::Object(oid) => {
                    let kid = self.js_string(values, k, meter)?;
                    if !writable(values, kid) { continue; }
                    if leaf { meter.member(false, 0)?; values.try_set(oid, kid, val)?; return Ok(()); }
                    let Some((child, fresh)) = child_box(values.object_get(oid, kid), next_key, values)? else { return Ok(()) };
                    if fresh { meter.member(false, 0)?; values.try_set(oid, kid, child)?; }
                    cur = child;
                }
                Value::Array(aid) => {
                    let Some(at) = array_idx(k) else { continue };
                    meter.over(at as u64 + 1, meter.caps.array, b"query array index", false, "maxArrayElements")?;
                    if leaf { meter.member(true, at)?; values.try_set_at(aid, at, val)?; return Ok(()); }
                    let Some((child, fresh)) = child_box(values.array(aid).get(at).copied(), next_key, values)? else { return Ok(()) };
                    if fresh { meter.member(true, at)?; values.try_set_at(aid, at, child)?; }
                    cur = child;
                }
                _ => return Ok(()),
            }
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn fromstream_op(&mut self, args: Args, prog: &Program, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        if self.current.phase == 0 {
            let Some(node) = arg_at(prog, args, 0) else { return self.emit(self.current.input) };
            return self.spawn(node, self.current.input);
        }
        let mut root = Value::Null;
        for j in 0..self.last_len() {
            meter.iteration()?;
            let Some(Value::Array(eid)) = self.last(j) else { continue };
            if values.array(eid).len() != 2 { continue; }
            let Some(&Value::Array(pid)) = values.array(eid).first() else { continue };
            let Some(&val) = values.array(eid).get(1) else { continue };
            let plen = values.array(pid).len();
            meter.depth(plen as u64)?;
            for &comp in values.array(pid) {
                meter.charge(1)?;
                match comp {
                    Value::Text(_) => {}
                    Value::Num(n) if n.is_finite() && n >= 0.0 && n == f64_trunc(n) => {
                        meter.over((n as u64).saturating_add(1), meter.caps.array, b"query array index", false, "maxArrayElements")?;
                    }
                    Value::Num(_) => {
                        meter.over(u64::MAX, meter.caps.array, b"query array index", false, "maxArrayElements")?;
                    }
                    _ => return Err(message(values.budget(), &[b"stream path components must be strings or integers"])),
                }
            }
            let mut keys = KVec::new_in(values.budget());
            keys.try_extend_from_slice(values.array(pid))?;
            self.set_stream_path(&mut root, keys.as_slice(), val, values, meter)?;
        }
        self.emit(root)
    }
}
