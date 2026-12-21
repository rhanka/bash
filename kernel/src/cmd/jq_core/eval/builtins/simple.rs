//! Zero-arg, type-predicate, inspection, and entry builtins (JQB PR 1).
use super::super::super::value::{ArrayId, Value, Values};
use super::super::{Eval, Meter, QueryFail};
use super::Builtin;

pub(super) fn type_name(v: Value) -> &'static [u8] {
    match v {
        Value::Missing | Value::Null => b"null",
        Value::Bool(_) => b"boolean",
        Value::Num(_) => b"number",
        Value::Text(_) => b"string",
        Value::Array(_) => b"array",
        Value::Object(_) => b"object",
    }
}

pub(super) fn pred_match(b: Builtin, v: Value) -> bool {
    match b {
        Builtin::Values => !matches!(v, Value::Null | Value::Missing),
        Builtin::Nulls => matches!(v, Value::Null),
        Builtin::Arrays => matches!(v, Value::Array(_)),
        Builtin::Objects => matches!(v, Value::Object(_)),
        Builtin::Iterables => matches!(v, Value::Array(_) | Value::Object(_)),
        Builtin::Booleans => matches!(v, Value::Bool(_)),
        Builtin::Numbers => matches!(v, Value::Num(_)),
        Builtin::Strings => matches!(v, Value::Text(_)),
        _ => !matches!(v, Value::Array(_) | Value::Object(_)),
    }
}

#[inline(never)]
pub(super) fn ascii_map(values: &mut Values, v: Value, upper: bool, meter: &mut Meter) -> Result<Value, QueryFail> {
    let Value::Text(id) = v else { return Ok(Value::Null) };
    let src = values.text(id);
    meter.charge(src.len() as u64)?;
    let mut buf = crate::mem::KBytes::new_in(values.budget());
    buf.try_reserve(src.len())?;
    for &b in src {
        buf.try_push(if upper { b.to_ascii_uppercase() } else { b.to_ascii_lowercase() })?;
    }
    let units = values.units(id) as u32;
    Ok(Value::Text(values.try_text(buf.as_slice(), units)?))
}

impl Eval {
    pub(super) fn length_val(&self, values: &Values, v: Value) -> Value {
        match v {
            Value::Array(id) => Value::Num(values.array(id).len() as f64),
            Value::Object(id) => Value::Num(values.object_len(id) as f64),
            Value::Text(id) => Value::Num(values.units(id) as f64),
            Value::Null | Value::Missing => Value::Num(0.0),
            Value::Num(n) => Value::Num(n.abs()),
            Value::Bool(_) => Value::Null,
        }
    }

    pub(super) fn add_fold(&mut self, values: &mut Values, arr: Option<ArrayId>, meter: &mut Meter)
        -> Result<Value, QueryFail>
    {
        let len = arr.map_or_else(|| self.last_len(), |id| values.array(id).len());
        let mut acc = Value::Null;
        for i in 0..len {
            if i > 0 { meter.iteration()?; }
            let item = arr.map_or_else(|| self.last(i), |id| values.array(id).get(i).copied()).unwrap_or(Value::Null);
            if matches!(item, Value::Bool(_)) { return Ok(Value::Null); }
            let next = self.add(values, acc, item, meter)?;
            if matches!(next, Value::Null) && !matches!(item, Value::Null | Value::Missing) { return Ok(Value::Null); }
            acc = next;
        }
        Ok(acc)
    }

    #[inline(never)]
    pub(super) fn to_entries(&mut self, values: &mut Values, v: Value, meter: &mut Meter) -> Result<Value, QueryFail> {
        let k_key = values.try_text(b"key", 3)?;
        let k_val = values.try_text(b"value", 5)?;
        let out = values.try_array()?;
        match v {
            Value::Object(id) => {
                values.keys_view(id, false, &mut self.keys, meter)?;
                for i in 0..self.keys.len() {
                    let Some(&k) = self.keys.as_slice().get(i) else { break };
                    let val = values.object_get(id, k).unwrap_or(Value::Null);
                    let entry = values.try_object()?;
                    meter.member(true, i)?;
                    values.try_set(entry, k_key, Value::Text(k))?;
                    values.try_set(entry, k_val, val)?;
                    values.try_push(out, Value::Object(entry))?;
                }
            }
            Value::Array(id) => {
                let len = values.array(id).len();
                for i in 0..len {
                    let Some(&val) = values.array(id).get(i) else { break };
                    let entry = values.try_object()?;
                    meter.member(true, i)?;
                    values.try_set(entry, k_key, Value::Num(i as f64))?;
                    values.try_set(entry, k_val, val)?;
                    values.try_push(out, Value::Object(entry))?;
                }
            }
            _ => return Ok(Value::Null),
        }
        Ok(Value::Array(out))
    }

    #[inline(never)]
    pub(super) fn from_entries(&mut self, values: &mut Values, v: Value, meter: &mut Meter) -> Result<Value, QueryFail> {
        let Value::Array(id) = v else { return Ok(Value::Null) };
        let key_names = [b"key".as_slice(), b"Key", b"name", b"Name", b"k"];
        let val_names = [b"value".as_slice(), b"Value", b"v"];
        let out = values.try_object()?;
        let len = values.array(id).len();
        for i in 0..len {
            meter.iteration()?;
            let Some(&Value::Object(entry)) = values.array(id).get(i) else { continue };
            let mut key = None;
            for &kn in &key_names {
                let kid = values.try_text(kn, kn.len() as u32)?;
                if let Some(kv) = values.object_get(entry, kid).filter(|v| !matches!(v, Value::Missing) && (kn == b"k" || !matches!(v, Value::Null))) { key = Some(kv); break; }
            }
            let Some(kv) = key else { continue };
            let k_id = self.js_string(values, kv, meter)?;
            let mut val = Value::Null;
            for &vn in &val_names {
                let vid = values.try_text(vn, vn.len() as u32)?;
                if let Some(vv) = values.object_get(entry, vid).filter(|v| !matches!(v, Value::Null | Value::Missing)) { val = vv; break; }
            }
            meter.member(false, 0)?;
            values.try_set(out, k_id, val)?;
        }
        Ok(Value::Object(out))
    }
}
