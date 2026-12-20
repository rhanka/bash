//! Iterative `contains`/`inside` and array aggregation helpers (JQB PR 1).
use super::super::super::value::{ArrayId, Value, Values};
use super::super::{Eval, Meter, QueryFail};
use super::Builtin;
use crate::mem::KVec;
use core::cmp::Ordering;

enum Ck { Pair(Value, Value), Each(ArrayId, Value) }

impl Eval {
    pub(super) fn contains_val(&mut self, values: &Values, a: Value, b: Value, meter: &mut Meter)
        -> Result<bool, QueryFail>
    {
        let mut stk = KVec::new_in(values.budget());
        let mut alts: KVec<(ArrayId, Value, usize, usize)> = KVec::new_in(values.budget());
        stk.try_push(Ck::Pair(a, b))?;
        while let Some(task) = stk.pop() {
            meter.iteration()?;
            let ok = match task {
                Ck::Each(xa, yv) => match values.array(xa).first().copied() {
                    Some(x0) => { alts.try_push((xa, yv, 0, stk.len()))?; stk.try_push(Ck::Pair(x0, yv))?; continue; }
                    None => false,
                },
                Ck::Pair(Value::Text(s), Value::Text(t)) => {
                    let (hs, nt) = (values.text(s), values.text(t));
                    meter.charge(hs.len() as u64 + nt.len() as u64)?;
                    nt.is_empty() || hs.windows(nt.len()).any(|w| w == nt)
                }
                Ck::Pair(Value::Array(xa), Value::Array(ya)) => {
                    for &yv in values.array(ya).iter().rev() { stk.try_push(Ck::Each(xa, yv))?; }
                    true
                }
                Ck::Pair(Value::Object(xo), Value::Object(yo)) => {
                    let mut ks = KVec::new_in(values.budget());
                    values.keys_view(yo, false, &mut ks, meter)?;
                    let all_in = ks.as_slice().iter().all(|&k| values.object_get(xo, k).is_some());
                    if all_in {
                        for &k in ks.as_slice() {
                            stk.try_push(Ck::Pair(
                                values.object_get(xo, k).unwrap_or(Value::Null),
                                values.object_get(yo, k).unwrap_or(Value::Null),
                            ))?;
                        }
                    }
                    all_in
                }
                Ck::Pair(x, y) => self.equal(values, x, y, meter)?,
            };
            if ok {
                while alts.as_slice().last().is_some_and(|a| stk.len() == a.3) { alts.pop(); }
            } else {
                let mut found = false;
                while let Some((xa, yv, idx, depth)) = alts.pop() {
                    stk.truncate(depth);
                    if let Some(&xn) = values.array(xa).get(idx + 1) {
                        alts.try_push((xa, yv, idx + 1, depth))?;
                        stk.try_push(Ck::Pair(xn, yv))?;
                        found = true;
                        break;
                    }
                }
                if !found { return Ok(false); }
            }
        }
        Ok(true)
    }

    pub(super) fn finish_by(&mut self, b: Builtin, aid: ArrayId, keys: &[Value],
        values: &mut Values, meter: &mut Meter) -> Result<Value, QueryFail>
    {
        let len = values.array(aid).len();
        if len == 0 {
            return match b {
                Builtin::Min | Builtin::MinBy | Builtin::Max | Builtin::MaxBy => Ok(Value::Null),
                _ => Ok(Value::Array(values.try_array()?)),
            };
        }
        if matches!(b, Builtin::Min | Builtin::MinBy | Builtin::Max | Builtin::MaxBy) {
            let max = matches!(b, Builtin::Max | Builtin::MaxBy);
            let mut best = 0usize;
            for i in 1..len {
                meter.iteration()?;
                let (Some(&kb), Some(&ki)) = (keys.get(best), keys.get(i)) else { break };
                let o = self.value_cmp(values, ki, kb, meter)?;
                if (max && o == Ordering::Greater) || (!max && o == Ordering::Less) { best = i; }
            }
            return Ok(values.array(aid).get(best).copied().unwrap_or(Value::Null));
        }
        let out = values.try_array()?;
        if b == Builtin::Unique {
            let mut kept: KVec<Value> = KVec::new_in(values.budget());
            for i in 0..len {
                let Some(&item) = values.array(aid).get(i) else { break };
                let mut dup = false;
                for &prev in kept.as_slice() {
                    meter.iteration()?;
                    if self.equal(values, item, prev, meter)? { dup = true; break; }
                }
                if !dup {
                    meter.member(true, kept.len())?;
                    kept.try_push(item)?;
                    values.try_push(out, item)?;
                }
            }
            return Ok(Value::Array(out));
        }
        if b == Builtin::GroupBy {
            let mut gkeys: KVec<(Value, ArrayId)> = KVec::new_in(values.budget());
            for i in 0..len {
                let (Some(&k), Some(&item)) = (keys.get(i), values.array(aid).get(i)) else { break };
                let mut target = None;
                for &(gk, gid) in gkeys.as_slice() {
                    meter.iteration()?;
                    if self.equal(values, k, gk, meter)? { target = Some(gid); break; }
                }
                let gid = match target {
                    Some(id) => id,
                    None => {
                        let id = values.try_array()?;
                        meter.member(true, gkeys.len())?;
                        gkeys.try_push((k, id))?;
                        values.try_push(out, Value::Array(id))?;
                        id
                    }
                };
                meter.member(true, values.array(gid).len())?;
                values.try_push(gid, item)?;
            }
            return Ok(Value::Array(out));
        }
        let mut pairs = KVec::new_in(values.budget());
        for i in 0..len {
            if let (Some(&k), Some(&item)) = (keys.get(i), values.array(aid).get(i)) { pairs.try_push((k, item))?; }
        }
        let sorted = self.sort_pairs(values, pairs.as_slice(), meter)?;
        let (mut prev_key, mut count) = (None, 0usize);
        for &si in sorted.as_slice() {
            let Some(&(k, item)) = pairs.as_slice().get(si) else { continue };
            if b == Builtin::UniqueBy {
                if let Some(pk) = prev_key { if self.equal(values, k, pk, meter)? { continue; } }
                prev_key = Some(k);
            }
            meter.member(true, count)?;
            count += 1;
            values.try_push(out, item)?;
        }
        Ok(Value::Array(out))
    }
}
