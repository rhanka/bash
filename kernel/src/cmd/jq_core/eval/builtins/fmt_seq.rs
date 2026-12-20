//! Tabular/text format builtins (`@csv`, `@tsv`, `@text`) and codepoints (`ascii`, `explode`, `implode`).
use super::super::super::json::{message, push_cp};
use super::super::super::value::{scalar, Cursor, Value, Values};
use super::super::{count_units, Eval, Meter, QueryFail};
use super::{text_of, Builtin};
use crate::mem::{KBytes, KVec};

impl Eval {
    pub(super) fn fmt_seq_op(&mut self, b: Builtin, v: Value, values: &mut Values, meter: &mut Meter)
        -> Result<Value, QueryFail>
    {
        match b {
            Builtin::AtCsv | Builtin::AtTsv => self.at_sep(b == Builtin::AtCsv, v, values, meter),
            Builtin::AtText => self.at_text(v, values, meter),
            Builtin::Ascii => match v {
                Value::Text(id) => Ok(Cursor::start().next(values.text(id))
                    .map_or(Value::Null, |(u, _)| Value::Num(u as f64))),
                _ => Ok(Value::Null),
            },
            Builtin::Explode => self.explode_val(v, values, meter),
            _ => self.implode_val(v, values, meter),
        }
    }

    fn js_str(&mut self, v: Value, values: &Values, out: &mut KBytes, meter: &mut Meter)
        -> Result<(), QueryFail>
    {
        let mut stk = KVec::new_in(values.budget());
        stk.try_push((v, false))?;
        while let Some((cur, sep)) = stk.pop() {
            meter.iteration()?;
            if sep { out.try_push(b',')?; }
            match cur {
                Value::Null | Value::Missing => {}
                Value::Text(id) => out.try_extend_from_slice(values.text(id))?,
                Value::Object(_) => {
                    return Err(message(values.budget(), &[b"Cannot convert object to primitive value"]));
                }
                Value::Array(aid) => {
                    for (i, &el) in values.array(aid).iter().enumerate().rev() {
                        stk.try_push((el, i > 0))?;
                    }
                }
                other => {
                    let part = self.compact(values, other, meter)?;
                    out.try_extend_from_slice(part.as_slice())?;
                }
            }
        }
        Ok(())
    }

    fn at_text(&mut self, v: Value, values: &mut Values, meter: &mut Meter) -> Result<Value, QueryFail> {
        if let Value::Text(_) = v { return Ok(v); }
        let mut out = KBytes::new_in(values.budget());
        self.js_str(v, values, &mut out, meter)?;
        meter.string(count_units(out.as_slice()) as u64)?;
        text_of(values, out.as_slice())
    }

    fn at_sep(&mut self, csv: bool, v: Value, values: &mut Values, meter: &mut Meter)
        -> Result<Value, QueryFail>
    {
        let Value::Array(aid) = v else { return Ok(Value::Null) };
        let len = values.array(aid).len();
        let (mut out, mut cell) = (KBytes::new_in(values.budget()), KBytes::new_in(values.budget()));
        for i in 0..len {
            if i > 0 { out.try_push(if csv { b',' } else { b'\t' })?; }
            cell.clear();
            let el = values.array(aid).get(i).copied().unwrap_or(Value::Null);
            self.js_str(el, values, &mut cell, meter)?;
            let bs = cell.as_slice();
            if csv && bs.iter().any(|c| matches!(c, b',' | b'"' | b'\n' | b'\r')) {
                out.try_push(b'"')?;
                for &c in bs {
                    if c == b'"' { out.try_extend_from_slice(b"\"\"")?; } else { out.try_push(c)?; }
                }
                out.try_push(b'"')?;
            } else if !csv {
                for &c in bs {
                    out.try_extend_from_slice(match c {
                        b'\t' => b"\\t", b'\n' => b"\\n", _ => core::slice::from_ref(&c),
                    })?;
                }
            } else {
                out.try_extend_from_slice(bs)?;
            }
            meter.string(count_units(out.as_slice()) as u64)?;
        }
        meter.charge(out.len() as u64)?;
        text_of(values, out.as_slice())
    }

    fn explode_val(&self, v: Value, values: &mut Values, meter: &mut Meter) -> Result<Value, QueryFail> {
        let Value::Text(id) = v else { return Ok(Value::Null) };
        let mut src = KBytes::new_in(values.budget());
        src.try_extend_from_slice(values.text(id))?;
        let out = values.try_array()?;
        let (mut at, mut n) = (0usize, 0usize);
        while at < src.len() {
            let (cp, len) = scalar(src.as_slice(), at);
            meter.member(true, n)?;
            n += 1;
            values.try_push(out, Value::Num(cp as f64))?;
            at = at.saturating_add(len);
        }
        Ok(Value::Array(out))
    }

    fn implode_val(&mut self, v: Value, values: &mut Values, meter: &mut Meter) -> Result<Value, QueryFail> {
        let Value::Array(aid) = v else {
            return Err(message(values.budget(), &[b"implode input must be an array"]));
        };
        let mut out = KBytes::new_in(values.budget());
        let len = values.array(aid).len();
        for i in 0..len {
            meter.iteration()?;
            let el = values.array(aid).get(i).copied().unwrap_or(Value::Null);
            let Value::Num(n) = el else {
                return Err(self.err_val(values, el, b" can't be imploded, unicode codepoint needs to be numeric", meter));
            };
            let t = crate::num::f64_trunc(n);
            let cp = if !t.is_finite() || t < 0.0 || t > 1_114_111.0 || (55_296.0..57_344.0).contains(&t) {
                0xFFFD
            } else { t as u32 };
            push_cp(&mut out, cp)?;
        }
        meter.string(count_units(out.as_slice()) as u64)?;
        text_of(values, out.as_slice())
    }
}
