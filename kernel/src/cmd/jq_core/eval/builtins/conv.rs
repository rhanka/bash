//! Conversion, reverse, join, and flatten builtins (JQB PR 1).
use super::super::super::json::{message, JsonMode, Reader};
use super::super::super::value::{ArrayId, Cursor, TextId, Value, Values};
use super::super::{count_units, put_unit, Eval, Meter, Next, QueryFail};
use crate::mem::{KBytes, KVec};

impl Eval {
    pub(super) fn to_num(&mut self, values: &Values, v: Value, meter: &mut Meter)
        -> Result<f64, QueryFail>
    {
        match v {
            Value::Num(n) => Ok(n),
            Value::Null | Value::Missing => Ok(0.0),
            Value::Bool(b) => Ok(if b { 1.0 } else { 0.0 }),
            Value::Text(id) => {
                let s = values.text(id);
                meter.charge(s.len() as u64)?;
                Ok(crate::num::parse_f64_strict(s).unwrap_or(f64::NAN))
            }
            Value::Array(id) => {
                let buf = self.js_str_buf(values, id, meter)?;
                Ok(crate::num::parse_f64_strict(buf.as_slice()).unwrap_or(f64::NAN))
            }
            Value::Object(_) => Err(message(values.budget(), &[b"Cannot convert object to primitive value"])),
        }
    }

    pub(super) fn js_str_buf(&mut self, values: &Values, root: ArrayId, meter: &mut Meter)
        -> Result<KBytes, QueryFail>
    {
        let mut stk = KVec::new_in(values.budget());
        stk.try_push((root, 0usize))?;
        let mut buf = KBytes::new_in(values.budget());
        while let Some((aid, idx)) = stk.pop() {
            let Some(&el) = values.array(aid).get(idx) else { continue };
            if idx > 0 { buf.try_push(b',')?; }
            stk.try_push((aid, idx + 1))?;
            meter.iteration()?;
            match el {
                Value::Null | Value::Missing => {}
                Value::Object(_) => return Err(message(values.budget(), &[b"Cannot convert object to primitive value"])),
                Value::Array(sub) => { meter.depth(stk.len() as u64)?; stk.try_push((sub, 0))?; }
                Value::Text(t) => buf.try_extend_from_slice(values.text(t))?,
                other => { let p = self.compact(values, other, meter)?; buf.try_extend_from_slice(p.as_slice())?; }
            }
            meter.string(buf.len() as u64)?;
        }
        meter.charge(buf.len() as u64)?;
        Ok(buf)
    }

    pub(super) fn js_string(&mut self, values: &mut Values, v: Value, meter: &mut Meter)
        -> Result<TextId, QueryFail>
    {
        match v {
            Value::Text(id) => Ok(id),
            Value::Null | Value::Missing => Ok(values.try_text(b"null", 4)?),
            Value::Object(_) => Err(message(values.budget(), &[b"Cannot convert object to primitive value"])),
            Value::Array(id) => {
                let buf = self.js_str_buf(values, id, meter)?;
                let units = count_units(buf.as_slice()) as u32;
                Ok(values.try_text(buf.as_slice(), units)?)
            }
            other => self.coerce_text(values, other, meter),
        }
    }

    #[inline(never)]
    pub(super) fn tonumber(&mut self, values: &mut Values, v: Value, meter: &mut Meter) -> Result<Value, QueryFail> {
        match v {
            Value::Num(n) => Ok(Value::Num(n)),
            Value::Text(id) => {
                let bytes = values.text(id);
                meter.charge(bytes.len() as u64)?;
                if !bytes.iter().all(|b| b.is_ascii_whitespace()) {
                    if let Some(n) = crate::num::parse_f64_strict(bytes) {
                        return Ok(Value::Num(if n == 0.0 { 0.0 } else { n }));
                    }
                }
                let shown = self.compact(values, v, meter)?;
                Err(message(values.budget(), &[shown.as_slice(), b" cannot be parsed as a number"]))
            }
            Value::Bool(_) => Err(message(values.budget(), &[b"boolean cannot be parsed as a number"])),
            _ => Err(message(values.budget(), &[b"object cannot be parsed as a number"])),
        }
    }

    #[inline(never)]
    pub(super) fn fromjson(&mut self, values: &mut Values, v: Value, meter: &mut Meter) -> Result<Value, QueryFail> {
        let Value::Text(id) = v else { return Ok(v) };
        let mut raw = KBytes::new_in(values.budget());
        raw.try_extend_from_slice(values.text(id))?;
        meter.charge(raw.len() as u64)?;
        let mut r = Reader::new(raw.as_slice(), JsonMode::Single, values.budget())?;
        match r.next(values, meter) {
            Ok(Next::Item(item)) => Ok(item),
            Err(e @ QueryFail::Fail(_)) => Err(e),
            _ => Err(message(values.budget(), &[b"Invalid JSON: ", raw.as_slice()])),
        }
    }

    #[inline(never)]
    pub(super) fn reverse_val(&mut self, values: &mut Values, v: Value, meter: &mut Meter) -> Result<Value, QueryFail> {
        match v {
            Value::Array(id) => {
                let out = values.try_array()?;
                let len = values.array(id).len();
                for i in (0..len).rev() {
                    let Some(&item) = values.array(id).get(i) else { break };
                    meter.member(true, len - 1 - i)?;
                    values.try_push(out, item)?;
                }
                Ok(Value::Array(out))
            }
            Value::Text(id) => {
                let bytes = values.text(id);
                meter.charge(bytes.len() as u64)?;
                let mut units_buf = KVec::new_in(values.budget());
                let mut cur = Cursor::start();
                while let Some((u, next)) = cur.next(bytes) {
                    units_buf.try_push(u)?;
                    cur = next;
                }
                self.text.clear();
                let s = units_buf.as_slice();
                let mut i = s.len();
                while let Some(&u) = i.checked_sub(1).and_then(|j| s.get(j)) {
                    i -= 1;
                    if (0xD800..0xDC00).contains(&u) {
                        if let Some(&lo) = i.checked_sub(1).and_then(|j| s.get(j)).filter(|&&c| (0xDC00..0xE000).contains(&c)) {
                            i -= 1;
                            put_unit(0x10000 + ((u - 0xD800) << 10) + (lo - 0xDC00), &mut self.text)?;
                            continue;
                        }
                    }
                    put_unit(u, &mut self.text)?;
                }
                Ok(Value::Text(values.try_text(self.text.as_slice(), s.len() as u32)?))
            }
            _ => Ok(Value::Null),
        }
    }

    #[inline(never)]
    pub(super) fn join_arr(&mut self, values: &mut Values, v: Value, sep_v: Value, meter: &mut Meter) -> Result<Value, QueryFail> {
        let Value::Array(id) = v else { return Ok(Value::Null) };
        let sep_id = self.js_string(values, sep_v, meter)?;
        let mut sep = KBytes::new_in(values.budget());
        sep.try_extend_from_slice(values.text(sep_id))?;
        self.text.clear();
        let len = values.array(id).len();
        for i in 0..len {
            meter.iteration()?;
            if i > 0 { self.append(sep.as_slice())?; }
            let item = values.array(id).get(i).copied().unwrap_or(Value::Null);
            match item {
                Value::Array(_) | Value::Object(_) => {
                    return Err(message(values.budget(), &[b"cannot join: contains arrays or objects"]));
                }
                Value::Null | Value::Missing => {}
                Value::Text(tid) => self.append(values.text(tid))?,
                other => {
                    let part = self.compact(values, other, meter)?;
                    self.append(part.as_slice())?;
                }
            }
            let u = count_units(self.text.as_slice()) as u64;
            meter.string(u)?;
        }
        meter.charge(self.text.len() as u64)?;
        let units = count_units(self.text.as_slice()) as u32;
        Ok(Value::Text(values.try_text(self.text.as_slice(), units)?))
    }

    pub(super) fn flatten_arr(&self, values: &mut Values, v: Value, depth: usize, meter: &mut Meter)
        -> Result<Value, QueryFail>
    {
        let Value::Array(root) = v else { return Ok(Value::Null) };
        let out = values.try_array()?;
        let mut stk = KVec::new_in(values.budget());
        stk.try_push((root, 0usize, 0usize))?;
        let mut count = 0usize;
        while let Some((aid, idx, d)) = stk.pop() {
            let Some(&item) = values.array(aid).get(idx) else { continue };
            stk.try_push((aid, idx + 1, d))?;
            meter.iteration()?;
            match item {
                Value::Array(sub) if d < depth => {
                    meter.depth(d as u64 + 1)?;
                    stk.try_push((sub, 0, d + 1))?;
                }
                other => {
                    meter.member(true, count)?;
                    count = count.saturating_add(1);
                    values.try_push(out, other)?;
                }
            }
        }
        Ok(Value::Array(out))
    }
}
