//! `tostream` and `truncate_stream` builtins (JQB PR 5).
use super::super::super::query::{Args, Program};
use super::super::super::value::{Value, Values};
use super::super::{Eval, Meter, QueryFail, DONE};
use super::arg_at;
use crate::mem::KVec;
use crate::num::f64_floor;

impl Eval {
    #[inline(never)]
    pub(super) fn tostream_op(&mut self, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let mut path = KVec::new_in(values.budget());
        let mut kstk = KVec::new_in(values.budget());
        self.items.clear();
        self.dims.clear();
        self.items.try_push(self.current.input)?;
        self.dims.try_push(0)?;
        kstk.try_push(Value::Missing)?;
        while let Some(v) = self.items.pop() {
            meter.iteration()?;
            let depth = self.dims.pop().unwrap_or(0) as usize;
            let key = kstk.pop().unwrap_or(Value::Missing);
            if depth > 0 { path.truncate(depth - 1); path.try_push(key)?; }
            match v {
                Value::Array(aid) if !values.array(aid).is_empty() => {
                    meter.depth(depth as u64 + 1)?;
                    for i in (0..values.array(aid).len()).rev() {
                        if let Some(&el) = values.array(aid).get(i) {
                            self.items.try_push(el)?;
                            self.dims.try_push((depth + 1) as u32)?;
                            kstk.try_push(Value::Num(i as f64))?;
                        }
                    }
                }
                Value::Object(oid) if values.object_len(oid) > 0 => {
                    meter.depth(depth as u64 + 1)?;
                    values.keys_in_order(oid, &mut self.keys, meter)?;
                    for i in (0..self.keys.len()).rev() {
                        if let Some(&k) = self.keys.as_slice().get(i) {
                            if let Some(el) = values.object_get(oid, k) {
                                self.items.try_push(el)?;
                                self.dims.try_push((depth + 1) as u32)?;
                                kstk.try_push(Value::Text(k))?;
                            }
                        }
                    }
                }
                _ => {
                    let p = values.try_array()?;
                    for (i, &pk) in path.as_slice().iter().enumerate() { meter.member(true, i)?; values.try_push(p, pk)?; }
                    let pair = values.try_array()?;
                    meter.member(true, 0)?; values.try_push(pair, Value::Array(p))?;
                    meter.member(true, 1)?; values.try_push(pair, v)?;
                    self.check_slot(self.current.acc.len(), meter)?;
                    self.acc(Value::Array(pair))?;
                }
            }
        }
        let ep = values.try_array()?;
        let end = values.try_array()?;
        values.try_push(end, Value::Array(ep))?;
        self.check_slot(self.current.acc.len(), meter)?;
        self.acc(Value::Array(end))?;
        self.phase(DONE);
        Ok(())
    }

    #[inline(never)]
    pub(super) fn truncate_stream_op(&mut self, args: Args, prog: &Program, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let input = self.current.input;
        if self.current.phase == 0 {
            let Some(node) = arg_at(prog, args, 0) else { self.phase(DONE); return Ok(()) };
            return self.spawn(node, input);
        }
        let n = match input {
            Value::Num(x) if x.is_nan() || x == f64::INFINITY => { self.phase(DONE); return Ok(()); }
            Value::Num(x) if x.is_finite() => f64_floor(x),
            Value::Num(_) => f64::NEG_INFINITY,
            _ => 0.0,
        };
        for j in 0..self.last_len() {
            meter.iteration()?;
            let Some(Value::Array(eid)) = self.last(j) else { continue };
            let elen = values.array(eid).len();
            if elen != 1 && elen != 2 { continue; }
            let Some(&Value::Array(pid)) = values.array(eid).first() else { continue };
            let plen = values.array(pid).len();
            if (plen as f64) <= n { continue; }
            let start = if n < 0.0 { (plen as f64 + n).max(0.0) as usize } else { n as usize };
            let val = if elen == 2 { values.array(eid).get(1).copied() } else { None };
            let np = values.try_array()?;
            for k in start..plen {
                if let Some(&pv) = values.array(pid).get(k) { meter.member(true, k - start)?; values.try_push(np, pv)?; }
            }
            let out = values.try_array()?;
            meter.member(true, 0)?; values.try_push(out, Value::Array(np))?;
            if let Some(v) = val { meter.member(true, 1)?; values.try_push(out, v)?; }
            self.check_slot(self.current.acc.len(), meter)?;
            self.acc(Value::Array(out))?;
        }
        self.phase(DONE);
        Ok(())
    }
}
