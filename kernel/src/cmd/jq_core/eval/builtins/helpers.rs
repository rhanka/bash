//! Value helpers and combinators: toboolean, trim*, bsearch (JQB PR 3).
use super::super::super::json::message;
use super::super::super::value::{scalar, Value, Values};
use super::super::{count_units, Eval, Meter, QueryFail};
use super::Builtin;
use crate::mem::KBytes;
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
}
