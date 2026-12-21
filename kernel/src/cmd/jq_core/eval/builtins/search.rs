//! String and array search builtins: `index`, `rindex`, `indices` (JQB PR 2).
use super::super::super::json::message;
use super::super::super::value::{Cursor, Value, Values};
use super::super::{units_at, Eval, Meter, QueryFail};
use super::Builtin;
use crate::mem::KBytes;

impl Eval {
    #[inline(never)]
    pub(super) fn search_op(&mut self, b: Builtin, needle: Value, values: &mut Values, meter: &mut Meter)
        -> Result<Value, QueryFail>
    {
        let (all, rev) = (b == Builtin::Indices, b == Builtin::RIndex);
        let (out, mut found, mut n) = (if all { Some(values.try_array()?) } else { None }, None, 0usize);
        match self.current.input {
            Value::Text(hid) => {
                let nid = self.coerce_text(values, needle, meter)?;
                let (hay, nd) = (values.text(hid), values.text(nid));
                if nd.is_empty() {
                    if all { return Err(message(values.budget(), &[b"Invalid array length"])); }
                    if !rev && hay.is_empty() { return Ok(Value::Null); }
                    return Ok(Value::Num(if rev { values.units(hid) as f64 } else { 0.0 }));
                }
                let (mut hcopy, mut ncopy) = (KBytes::new_in(values.budget()), KBytes::new_in(values.budget()));
                hcopy.try_extend_from_slice(hay)?;
                ncopy.try_extend_from_slice(nd)?;
                let (mut pos, mut u16_at) = (Cursor::start(), 0usize);
                while pos.at < hcopy.len() {
                    meter.charge(ncopy.len() as u64)?;
                    if units_at(hcopy.as_slice(), pos, ncopy.as_slice()).is_some() {
                        if let Some(aid) = out { meter.member(true, n)?; n += 1; values.try_push(aid, Value::Num(u16_at as f64))?; }
                        else if !rev { return Ok(Value::Num(u16_at as f64)); } else { found = Some(u16_at); }
                    }
                    let Some((_, next)) = pos.next(hcopy.as_slice()) else { break };
                    pos = next; u16_at += 1;
                }
                Ok(out.map_or_else(|| found.map_or(Value::Null, |i| Value::Num(i as f64)), Value::Array))
            }
            Value::Array(hid) => {
                let hlen = values.array(hid).len();
                let (sub, slen) = match needle { Value::Array(nid) => (Some(nid), values.array(nid).len()), _ => (None, 1) };
                if slen == 0 {
                    if let Some(aid) = out {
                        for i in 0..=hlen { meter.member(true, i)?; values.try_push(aid, Value::Num(i as f64))?; }
                        return Ok(Value::Array(aid));
                    }
                    return Ok(Value::Num(if rev { hlen as f64 } else { 0.0 }));
                }
                if slen > hlen { return Ok(out.map_or(Value::Null, Value::Array)); }
                for i in 0..=(hlen - slen) {
                    meter.iteration()?;
                    let ok = match sub {
                        Some(nid) => {
                            let mut eq = true;
                            for j in 0..slen {
                                let (Some(&a), Some(&c)) = (values.array(hid).get(i + j), values.array(nid).get(j)) else { eq = false; break };
                                if !self.equal(values, a, c, meter)? { eq = false; break; }
                            }
                            eq
                        }
                        None => values.array(hid).get(i).copied().map_or(Ok(false), |a| self.equal(values, a, needle, meter))?,
                    };
                    if ok {
                        if let Some(aid) = out { meter.member(true, n)?; n += 1; values.try_push(aid, Value::Num(i as f64))?; }
                        else if !rev { return Ok(Value::Num(i as f64)); } else { found = Some(i); }
                    }
                }
                Ok(out.map_or_else(|| found.map_or(Value::Null, |i| Value::Num(i as f64)), Value::Array))
            }
            _ => Ok(out.map_or(Value::Null, Value::Array)),
        }
    }
}
