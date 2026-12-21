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
        let input = self.current.input;
        let all = b == Builtin::Indices;
        let rev = b == Builtin::RIndex;
        match input {
            Value::Text(hid) => {
                let nid = self.coerce_text(values, needle, meter)?;
                let (hay, nd) = (values.text(hid), values.text(nid));
                if nd.is_empty() {
                    if all { return Err(message(values.budget(), &[b"Invalid array length"])); }
                    return Ok(Value::Num(if rev { values.units(hid) as f64 } else { 0.0 }));
                }
                let mut hcopy = KBytes::new_in(values.budget());
                let mut ncopy = KBytes::new_in(values.budget());
                hcopy.try_extend_from_slice(hay)?;
                ncopy.try_extend_from_slice(nd)?;
                let out = if all { Some(values.try_array()?) } else { None };
                let (mut pos, mut u16_at, mut found, mut n) = (Cursor::start(), 0usize, None, 0usize);
                while pos.at < hcopy.len() {
                    meter.charge(ncopy.len() as u64)?;
                    if units_at(hcopy.as_slice(), pos, ncopy.as_slice()).is_some() {
                        if let Some(aid) = out {
                            meter.member(true, n)?;
                            n += 1;
                            values.try_push(aid, Value::Num(u16_at as f64))?;
                        } else if !rev {
                            return Ok(Value::Num(u16_at as f64));
                        } else {
                            found = Some(u16_at);
                        }
                    }
                    let Some((_, next)) = pos.next(hcopy.as_slice()) else { break };
                    pos = next;
                    u16_at += 1;
                }
                Ok(out.map_or_else(|| found.map_or(Value::Null, |i| Value::Num(i as f64)), Value::Array))
            }
            Value::Array(hid) => {
                let hlen = values.array(hid).len();
                let (sub, slen) = match needle {
                    Value::Array(nid) => (Some(nid), values.array(nid).len()),
                    _ => (None, 1),
                };
                if slen == 0 {
                    if all {
                        let out = values.try_array()?;
                        for i in 0..=hlen { meter.member(true, i)?; values.try_push(out, Value::Num(i as f64))?; }
                        return Ok(Value::Array(out));
                    }
                    return Ok(Value::Num(if rev { hlen as f64 } else { 0.0 }));
                }
                if slen > hlen {
                    return Ok(if all { Value::Array(values.try_array()?) } else { Value::Null });
                }
                let out = if all { Some(values.try_array()?) } else { None };
                let (mut found, mut n) = (None, 0usize);
                for i in 0..=(hlen - slen) {
                    meter.iteration()?;
                    let ok = match sub {
                        Some(nid) => {
                            let mut eq = true;
                            for j in 0..slen {
                                let (Some(&a), Some(&c)) = (values.array(hid).get(i + j), values.array(nid).get(j))
                                    else { eq = false; break };
                                if !self.equal(values, a, c, meter)? { eq = false; break; }
                            }
                            eq
                        }
                        None => match values.array(hid).get(i).copied() {
                            Some(a) => self.equal(values, a, needle, meter)?,
                            None => false,
                        },
                    };
                    if ok {
                        if let Some(aid) = out {
                            meter.member(true, n)?;
                            n += 1;
                            values.try_push(aid, Value::Num(i as f64))?;
                        } else if !rev {
                            return Ok(Value::Num(i as f64));
                        } else {
                            found = Some(i);
                        }
                    }
                }
                Ok(out.map_or_else(|| found.map_or(Value::Null, |i| Value::Num(i as f64)), Value::Array))
            }
            _ => Ok(if all { Value::Array(values.try_array()?) } else { Value::Null }),
        }
    }
}
