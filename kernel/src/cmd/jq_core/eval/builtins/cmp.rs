//! Value ordering and stable heapsort (JQB PR 1).
use super::super::super::value::{text_cmp, Value, Values};
use super::super::{comparable, Eval, Meter, QueryFail};
use crate::mem::KVec;
use core::cmp::Ordering;

fn type_rank(v: Value) -> u8 {
    match comparable(v) {
        Value::Missing | Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Num(_) => 2,
        Value::Text(_) => 3,
        Value::Array(_) => 4,
        Value::Object(_) => 5,
    }
}

enum CmpTask { Pair(Value, Value), Ord(Ordering) }

impl Eval {
    /// Iterative jq value comparison (`null < bool < number < string < array < object`).
    pub(super) fn value_cmp(&mut self, values: &Values, a: Value, b: Value, meter: &mut Meter)
        -> Result<Ordering, QueryFail>
    {
        let mut stk = KVec::new_in(values.budget());
        stk.try_push(CmpTask::Pair(a, b))?;
        while let Some(task) = stk.pop() {
            match task {
                CmpTask::Ord(o) if o != Ordering::Equal => return Ok(o),
                CmpTask::Ord(_) => {}
                CmpTask::Pair(x, y) => {
                    meter.charge(1)?;
                    let (x, y) = (comparable(x), comparable(y));
                    let (rx, ry) = (type_rank(x), type_rank(y));
                    if rx != ry { return Ok(rx.cmp(&ry)); }
                    match (x, y) {
                        (Value::Bool(p), Value::Bool(q)) if p != q => return Ok(p.cmp(&q)),
                        (Value::Num(p), Value::Num(q)) => {
                            let o = p.partial_cmp(&q).unwrap_or(Ordering::Equal);
                            if o != Ordering::Equal { return Ok(o); }
                        }
                        (Value::Text(p), Value::Text(q)) => {
                            let (px, qy) = (values.text(p), values.text(q));
                            meter.charge(px.len() as u64 + qy.len() as u64)?;
                            let o = text_cmp(px, qy);
                            if o != Ordering::Equal { return Ok(o); }
                        }
                        (Value::Array(p), Value::Array(q)) => {
                            let (pa, qa) = (values.array(p), values.array(q));
                            let n = pa.len().min(qa.len());
                            stk.try_push(CmpTask::Ord(pa.len().cmp(&qa.len())))?;
                            for i in (0..n).rev() {
                                if let (Some(&av), Some(&bv)) = (pa.get(i), qa.get(i)) {
                                    stk.try_push(CmpTask::Pair(av, bv))?;
                                }
                            }
                        }
                        (Value::Object(p), Value::Object(q)) => {
                            let (mut kp, mut kq) = (KVec::new_in(values.budget()), KVec::new_in(values.budget()));
                            values.keys_view(p, true, &mut kp, meter)?;
                            values.keys_view(q, true, &mut kq, meter)?;
                            let n = kp.len().min(kq.len());
                            stk.try_push(CmpTask::Ord(kp.len().cmp(&kq.len())))?;
                            for i in (0..n).rev() {
                                if let (Some(&ka), Some(&kb)) = (kp.as_slice().get(i), kq.as_slice().get(i)) {
                                    stk.try_push(CmpTask::Pair(
                                        values.object_get(p, ka).unwrap_or(Value::Null),
                                        values.object_get(q, kb).unwrap_or(Value::Null),
                                    ))?;
                                }
                            }
                            for i in (0..n).rev() {
                                if let (Some(&ka), Some(&kb)) = (kp.as_slice().get(i), kq.as_slice().get(i)) {
                                    stk.try_push(CmpTask::Pair(Value::Text(ka), Value::Text(kb)))?;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(Ordering::Equal)
    }

    /// Stable heapsort of `(key, item)` indices.
    pub(super) fn sort_pairs(&mut self, values: &Values, pairs: &[(Value, Value)], meter: &mut Meter)
        -> Result<KVec<usize>, QueryFail>
    {
        let n = pairs.len();
        meter.sort(n)?;
        let mut idx = KVec::new_in(values.budget());
        for i in 0..n { idx.try_push(i)?; }
        for root in (0..n / 2).rev() { self.sift_pair(values, pairs, idx.as_mut_slice(), root, meter)?; }
        for end in (1..n).rev() {
            idx.as_mut_slice().swap(0, end);
            if let Some(sub) = idx.as_mut_slice().get_mut(..end) {
                self.sift_pair(values, pairs, sub, 0, meter)?;
            }
        }
        Ok(idx)
    }

    fn sift_pair(&mut self, values: &Values, pairs: &[(Value, Value)], idx: &mut [usize],
        mut root: usize, meter: &mut Meter) -> Result<(), QueryFail>
    {
        while root < idx.len() / 2 {
            let mut c = root * 2 + 1;
            if c + 1 < idx.len() && self.pair_lt(values, pairs, idx, c, c + 1, meter)? { c += 1; }
            if !self.pair_lt(values, pairs, idx, root, c, meter)? { break; }
            idx.swap(root, c);
            root = c;
        }
        Ok(())
    }

    fn pair_lt(&mut self, values: &Values, pairs: &[(Value, Value)], idx: &[usize],
        a: usize, b: usize, meter: &mut Meter) -> Result<bool, QueryFail>
    {
        let (Some(&ia), Some(&ib)) = (idx.get(a), idx.get(b)) else { return Ok(false) };
        let (Some(&(ka, _)), Some(&(kb, _))) = (pairs.get(ia), pairs.get(ib)) else { return Ok(false) };
        let o = self.value_cmp(values, ka, kb, meter)?;
        Ok(o == Ordering::Less || (o == Ordering::Equal && ia < ib))
    }
}
