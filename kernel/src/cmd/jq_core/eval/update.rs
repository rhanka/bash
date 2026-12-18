//! L15a-1 §5.6. Each step holds one immutable source and its partially rebuilt
//! container. The selector survives across siblings, the cursors restart.
use super::*;

pub(super) struct Step {
    key: Option<Value>, // None selects every member.
    source: Value,
    output: Value,
    pos: u64,
    end: u64,
    index: u64,
    slot: Option<TextId>,
}

impl Step {
    fn new(key: Option<Value>) -> Self {
        Self { key, source: Value::Null, output: Value::Null, pos: 0, end: 0, index: 0, slot: None }
    }

    fn open(&mut self, source: Value, root: bool, values: &mut Values, meter: &Meter)
        -> Result<bool, QueryFail> {
        *self = Self::new(self.key);
        self.source = source;
        let mut len = match (source, self.key) {
            (Value::Object(id), None | Some(Value::Text(_))) => {
                let extra = matches!(self.key, Some(Value::Text(k)) if values.object_get(id, k).is_none());
                (values.object_len(id) as u64).saturating_add(u64::from(extra))
            }
            (Value::Array(id), None | Some(Value::Num(_))) => values.array(id).len() as u64,
            (Value::Null, Some(Value::Num(_))) if root => 0,
            _ => return Ok(false),
        };
        if let Some(Value::Num(n)) = self.key {
            let error = |s: &[u8]| build(values.budget(), |p| p.bytes(s));
            if n.is_nan() { return Err(error(b"Cannot set array element at NaN index")) }
            if !n.is_finite() { return Err(error(b"array index must be finite")) }
            let n = n.trunc();
            let at = if n < 0.0 { len as f64 + n } else { n };
            if at < 0.0 {
                if source == Value::Null { return Err(error(b"Out of bounds negative array index")) }
                return Ok(false);
            }
            if at >= (1u64 << 29) as f64 { return Err(error(b"Array index too large")) }
            self.index = at as u64;
            len = len.max(self.index.saturating_add(1));
        }
        meter.over(len, meter.caps.array, b"query array index", false, "maxArrayElements")?;
        meter.over(meter.elements.saturating_add(len), meter.caps.elements,
            b"query result element", false, "maxQueryElements")?;
        self.end = len;
        self.output = if matches!(source, Value::Object(_)) {
            Value::Object(values.try_object()?)
        } else {
            Value::Array(values.try_array()?)
        };
        Ok(true)
    }

    // Return one member and whether the rest of the path applies to it.
    fn next(&mut self, values: &Values) -> Option<(Value, bool)> {
        if let Value::Object(id) = self.source {
            if let Some((key, after)) = values.next_key(id, self.pos) {
                self.pos = after;
                self.slot = Some(key);
                let selected = self.key.is_none() || self.key == Some(Value::Text(key));
                return Some((values.object_get(id, key)?, selected));
            }
            if let Some(Value::Text(key)) = self.key {
                if self.pos != u64::MAX && values.object_get(id, key).is_none() {
                    self.pos = u64::MAX;
                    self.slot = Some(key);
                    return Some((Value::Missing, true));
                }
            }
            return None;
        }
        let at = self.pos;
        if at >= self.end { return None }
        self.pos = at.checked_add(1)?;
        let selected = self.key.is_none() || self.index == at;
        let old = match self.source {
            Value::Array(id) => values.array(id).get(at as usize).copied().unwrap_or(Value::Missing),
            _ => Value::Null,
        };
        Some((if selected { old } else { stored(old) }, selected))
    }

    fn put(&self, value: Value, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        match (self.output, self.slot) {
            (Value::Array(id), _) => {
                meter.member(true, values.array(id).len())?;
                values.try_push(id, stored(value))?;
            }
            (Value::Object(id), Some(key)) => {
                if values.object_get(id, key).is_none() {
                    meter.member(true, values.object_len(id))?;
                }
                values.try_set(id, key, stored(value))?;
            }
            _ => return Err(crate::mem::MemError::Overflow.into()),
        }
        Ok(())
    }
}

fn stored(v: Value) -> Value {
    if v == Value::Missing { Value::Null } else { v }
}
