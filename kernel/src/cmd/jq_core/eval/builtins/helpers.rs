//! Value helpers and combinators: toboolean, trim*, bsearch (JQB PR 3).
use super::super::super::json::message;
use super::super::super::query::{Args, Program};
use super::super::super::value::{scalar, Value, Values};
use super::super::{count_units, Eval, Meter, QueryFail, DONE};
use super::{arg_at, Builtin};
use crate::mem::{KBytes, KVec};
use core::cmp::Ordering;

impl Eval {
    #[inline(never)]
    pub(super) fn helper_op(
        &mut self,
        b: Builtin,
        v: Value,
        values: &mut Values,
        meter: &mut Meter,
    ) -> Result<Value, QueryFail> {
        match b {
            Builtin::ToBoolean => match v {
                Value::Bool(_) => Ok(v),
                Value::Text(id) if values.text(id) == b"true" => Ok(Value::Bool(true)),
                Value::Text(id) if values.text(id) == b"false" => Ok(Value::Bool(false)),
                _ => Err(self.err_val(values, v, b" cannot be parsed as a boolean", meter)),
            },
            _ => self.trim_val(b, v, values, meter),
        }
    }

    #[inline(never)]
    fn trim_val(
        &mut self,
        b: Builtin,
        v: Value,
        values: &mut Values,
        meter: &mut Meter,
    ) -> Result<Value, QueryFail> {
        let Value::Text(id) = v else {
            return Err(message(values.budget(), &[b"trim input must be a string"]));
        };
        let bytes = values.text(id);
        meter.charge(bytes.len() as u64)?;
        let do_left = matches!(b, Builtin::Trim | Builtin::LTrim);
        let do_right = matches!(b, Builtin::Trim | Builtin::RTrim);
        let mut start = 0usize;
        if do_left {
            while start < bytes.len() {
                let (cp, len) = scalar(bytes, start);
                if !crate::num::is_js_ws_cp(cp) { break; }
                start = start.saturating_add(len);
            }
        }
        let end = if do_right {
            let (mut end, mut pos) = (start, start);
            while pos < bytes.len() {
                let (cp, len) = scalar(bytes, pos);
                pos = pos.saturating_add(len);
                if !crate::num::is_js_ws_cp(cp) { end = pos; }
            }
            end
        } else {
            bytes.len()
        };
        if start == 0 && end == bytes.len() {
            return Ok(v);
        }
        let mut out = KBytes::new_in(values.budget());
        out.try_extend_from_slice(bytes.get(start..end).unwrap_or(&[]))?;
        let units = count_units(out.as_slice()) as u32;
        Ok(Value::Text(values.try_text(out.as_slice(), units)?))
    }

    #[inline(never)]
    pub(super) fn bsearch_val(
        &mut self,
        input: Value,
        target: Value,
        values: &Values,
        meter: &mut Meter,
    ) -> Result<Value, QueryFail> {
        let Value::Array(aid) = input else {
            return Err(self.err_val(values, input, b" cannot be searched from", meter));
        };
        let len = values.array(aid).len();
        let (mut lo, mut hi) = (0usize, len);
        while lo < hi {
            meter.iteration()?;
            let mid = lo + (hi - lo) / 2;
            let mv = values.array(aid).get(mid).copied().unwrap_or(Value::Null);
            if self.value_cmp(values, mv, target, meter)? == Ordering::Less {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let found = lo < len && {
            let lv = values.array(aid).get(lo).copied().unwrap_or(Value::Null);
            self.value_cmp(values, lv, target, meter)? == Ordering::Equal
        };
        Ok(Value::Num(if found { lo as f64 } else { -(lo as f64) - 1.0 }))
    }

    #[inline(never)]
    pub(super) fn transpose_val(
        &self,
        input: Value,
        values: &mut Values,
        meter: &mut Meter,
    ) -> Result<Value, QueryFail> {
        let Value::Array(aid) = input else { return Ok(Value::Null) };
        let rows = values.array(aid).len();
        let mut max_len = 0usize;
        for r in 0..rows {
            if let Some(&Value::Array(sub)) = values.array(aid).get(r) {
                max_len = max_len.max(values.array(sub).len());
            }
        }
        let out = values.try_array()?;
        for col in 0..max_len {
            let row = values.try_array()?;
            for r in 0..rows {
                meter.iteration()?;
                let v = match values.array(aid).get(r).copied() {
                    Some(Value::Array(sub)) => values.array(sub).get(col).copied().unwrap_or(Value::Null),
                    _ => Value::Null,
                };
                meter.member(true, r)?;
                values.try_push(row, v)?;
            }
            meter.member(true, col)?;
            values.try_push(out, Value::Array(row))?;
        }
        Ok(Value::Array(out))
    }

    #[inline(never)]
    fn emit_product(
        &mut self,
        pools: &[Value],
        values: &mut Values,
        meter: &mut Meter,
    ) -> Result<(), QueryFail> {
        let n = pools.len();
        if n == 0 {
            let empty = values.try_array()?;
            self.check_slot(self.current.acc.len(), meter)?;
            self.acc(Value::Array(empty))?;
            return Ok(());
        }
        for &p in pools {
            let Value::Array(sub) = p else { return Ok(()) };
            if values.array(sub).is_empty() { return Ok(()); }
        }
        self.dims.clear();
        for _ in 0..n { self.dims.try_push(0)?; }
        loop {
            meter.iteration()?;
            let row = values.try_array()?;
            for k in 0..n {
                let (Some(&Value::Array(sub)), Some(&idx)) = (pools.get(k), self.dims.as_slice().get(k)) else { break };
                let v = values.array(sub).get(idx as usize).copied().unwrap_or(Value::Null);
                meter.member(true, k)?;
                values.try_push(row, v)?;
            }
            self.check_slot(self.current.acc.len(), meter)?;
            self.acc(Value::Array(row))?;
            let mut carry = n;
            while carry > 0 {
                carry -= 1;
                let Some(&Value::Array(sub)) = pools.get(carry) else { return Ok(()) };
                let len = values.array(sub).len() as u32;
                let Some(d) = self.dims.as_mut_slice().get_mut(carry) else { return Ok(()) };
                *d += 1;
                if *d < len { break; }
                *d = 0;
                if carry == 0 { return Ok(()); }
            }
        }
    }

    #[inline(never)]
    pub(super) fn combinations_op(
        &mut self,
        args: Args,
        prog: &Program,
        values: &mut Values,
        meter: &mut Meter,
    ) -> Result<(), QueryFail> {
        let input = self.current.input;
        if args.len == 0 {
            if let Value::Array(aid) = input {
                let mut pools = KVec::new_in(values.budget());
                pools.try_extend_from_slice(values.array(aid))?;
                self.emit_product(pools.as_slice(), values, meter)?;
            }
            self.phase(DONE);
            return Ok(());
        }
        if self.current.phase == 0 {
            let Some(n_node) = arg_at(prog, args, 0) else { self.phase(DONE); return Ok(()) };
            return self.spawn(n_node, input);
        }
        for j in 0..self.last_len() {
            let Some(nv) = self.last(j) else { continue };
            let count = match nv {
                Value::Num(x) if x.is_finite() && x >= 0.0 && x == crate::num::f64_trunc(x) => x as usize,
                _ => return Err(message(values.budget(), &[b"combinations length must be a finite non-negative integer"])),
            };
            let Value::Array(aid) = input else { continue };
            if count > 0 && values.array(aid).is_empty() { continue; }
            meter.over(count as u64, meter.caps.elements, b"query result element", false, "maxQueryElements")?;
            let mut pools = KVec::new_in(values.budget());
            for _ in 0..count { pools.try_push(input)?; }
            self.emit_product(pools.as_slice(), values, meter)?;
        }
        self.phase(DONE);
        Ok(())
    }
}
