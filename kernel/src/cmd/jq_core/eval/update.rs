//! L15a-1 §5.6. Each step holds one immutable source and its partially rebuilt
//! container. The selector survives across siblings, the cursors restart.
use super::*;
use super::super::query::Update;
mod paths;
mod extract;

pub(super) struct Step {
    pub(super) key: Option<Value>, // None selects every member.
    pub(super) source: Value,
    pub(super) output: Value,
    pub(super) pos: u64,
    end: u64,
    index: u64,
    slot: Option<TextId>,
}

impl Step {
    fn new(key: Option<Value>) -> Self {
        Self { key, source: Value::Null, output: Value::Null, pos: 0, end: 0, index: 0, slot: None }
    }

    pub(super) fn raw(source: Value, key: Option<Value>, pos: u64) -> Self {
        Self { key, source, output: Value::Null, pos, end: 0, index: 0, slot: None }
    }

    fn open(&mut self, source: Value, root: bool, append: Value, values: &mut Values, meter: &Meter)
        -> Result<bool, QueryFail> {
        *self = Self::new(self.key);
        self.source = source;
        let mut len = match (source, self.key) {
            (Value::Object(_), Some(Value::Text(k))) if !writable(values, k) => return Ok(false),
            (Value::Object(id), None | Some(Value::Text(_))) => {
                let extra = matches!(self.key, Some(Value::Text(k)) if values.object_get(id, k).is_none());
                (values.object_len(id) as u64).saturating_add(u64::from(extra))
            }
            (Value::Array(id), None | Some(Value::Num(_))) => values.array(id).len() as u64,
            (Value::Null, Some(Value::Num(_))) if root => 0,
            _ => return Ok(false),
        };
        if let Some(Value::Num(n)) = self.key {
            let error = |s: &[u8]| message(values.budget(), &[s]);
            if n.is_nan() { return Err(error(b"Cannot set array element at NaN index")) }
            if !n.is_finite() { return Err(error(b"array index must be finite")) }
            let n = crate::num::f64_trunc(n);
            let at = if n < 0.0 { len as f64 + n } else { n };
            if at < 0.0 {
                if source == Value::Null { return Err(error(b"Out of bounds negative array index")) }
                return Ok(false);
            }
            if at >= (1u64 << 29) as f64 { return Err(error(b"Array index too large")) }
            self.index = at as u64;
            len = len.max(self.index.saturating_add(1));
        }
        // Both lengths are known before an array append. Merges charge new
        // keys individually since the second object may overwrite any key.
        let size = match (source, append) {
            (Value::Array(_), Value::Array(b)) => len.saturating_add(values.array(b).len() as u64),
            _ => len,
        };
        meter.over(size, meter.caps.array, b"query array index", false, "maxArrayElements")?;
        meter.over(meter.elements.saturating_add(size), meter.caps.elements,
            b"query result element", false, "maxQueryElements")?;
        self.end = len;
        self.output = if matches!(source, Value::Object(_)) || matches!(append, Value::Object(_)) {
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

const SELECT: u8 = 1;
const KEY: u8 = 2;
const ENTER: u8 = 3;
const RHS: u8 = 4;
const COPY: u8 = 5;
const RETURN: u8 = 6;
const ADD_LEFT: u8 = 7;
const ADD_RIGHT: u8 = 8;
const TEXT_LEFT: u8 = 9;
const TEXT_RIGHT: u8 = 10;

impl Eval {
    fn selector(&mut self, key: Option<Value>, base: u32, meter: &Meter) -> Result<(), QueryFail> {
        let len = self.current.path.len();
        meter.depth(self.stack.len().saturating_add(len) as u64 + 1)?;
        self.check_slot(len, meter)?;
        self.current.path.try_push(Step::new(key))?;
        self.current.j = base as usize;
        self.phase(SELECT);
        Ok(())
    }

    fn first_update_result(&mut self, meter: &Meter) -> Result<Value, QueryFail> {
        meter.over(self.last_len() as u64, meter.caps.elements,
            b"query result element", false, "maxQueryElements")?;
        let value = self.last(0).unwrap_or(Value::Null);
        self.cut(0);
        Ok(value)
    }

    // Resolve dynamic keys from the outside in, once on the original input.
    // Walking the resulting vector backwards then visits parents before children.
    #[inline(never)]
    pub(super) fn update(&mut self, op: Update, left: u32, right: u32, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let (input, at, cur) = (self.current.input, self.current.i, self.current.cur);
        match self.current.phase {
            0 => {
                self.current.j = left as usize;
                self.phase(SELECT);
            }
            SELECT => match prog.nodes.as_slice().get(self.current.j).copied() {
                Some(Node::Field { base, name }) => self.selector(Some(Value::Text(name)), base, meter)?,
                Some(Node::Iterate { base }) => self.selector(None, base, meter)?,
                Some(Node::Index { base, index }) => {
                    self.current.j = base as usize;
                    self.spawn(index, input)?;
                }
                _ => {
                    self.current.cur = input;
                    self.current.i = self.current.path.len();
                    self.phase(ENTER);
                }
            },
            KEY => {
                let key = self.first_update_result(meter)?;
                self.selector(Some(key), self.current.j as u32, meter)?;
            }
            ENTER if at == 0 => {
                self.spawn(right, if op == Update::Modify { cur } else { input })?;
            }
            ENTER => {
                let root = at == self.current.path.len();
                let step = self.current.path.as_mut_slice().get_mut(at - 1)
                    .ok_or(crate::mem::MemError::Overflow)?;
                if step.open(cur, root, Value::Null, values, meter)? {
                    self.current.i = at - 1;
                    self.phase(COPY);
                } else {
                    self.phase(RETURN);
                }
            }
            COPY => {
                let step = self.current.path.as_mut_slice().get_mut(at)
                    .ok_or(crate::mem::MemError::Overflow)?;
                match step.next(values) {
                    Some((_, true)) if step.slot.is_some_and(|k| !writable(values, k)) => {}
                    Some((old, true)) => {
                        self.current.cur = old;
                        self.phase(ENTER);
                    }
                    Some((old, false)) => step.put(old, values, meter)?,
                    None => {
                        self.current.cur = step.output;
                        self.current.i = at.saturating_add(1);
                        self.phase(RETURN);
                    }
                }
            }
            RHS => {
                let rhs = self.first_update_result(meter)?;
                self.apply_update(op, cur, rhs, values, meter)?;
            }
            ADD_LEFT | ADD_RIGHT => self.add_members(values, meter)?,
            TEXT_LEFT | TEXT_RIGHT => self.add_chunk(values, meter)?,
            RETURN => {
                if let Some(step) = self.current.path.as_slice().get(at) {
                    step.put(cur, values, meter)?;
                    self.phase(COPY);
                } else {
                    self.emit(cur)?;
                }
            }
            _ => return Err(crate::mem::MemError::Overflow.into()),
        }
        Ok(())
    }

    // Compound operators have narrower type dispatch than binary filters
    // (28b). Division and remainder keep binary64 nonfinite results.
    fn apply_update(&mut self, op: Update, old: Value, rhs: Value, values: &mut Values,
        meter: &mut Meter) -> Result<(), QueryFail> {
        self.phase(RETURN);
        self.current.cur = match (op, old, rhs) {
            (Update::Assign | Update::Modify, _, _) => rhs,
            (Update::Compound(Op::Alt), _, _) => if truthy(old) { old } else { rhs },
            (Update::Compound(Op::Div), Value::Num(a), Value::Num(b)) => Value::Num(a / b),
            (Update::Compound(Op::Rem), Value::Num(a), Value::Num(b)) => Value::Num(a % b),
            (Update::Compound(bin), Value::Num(_), Value::Num(_)) => {
                self.arith(values, bin, old, rhs, meter)?
            }
            (Update::Compound(Op::Add), Value::Array(_) | Value::Object(_),
                Value::Array(_) | Value::Object(_)) => {
                let mut copy = Step::new(None);
                copy.open(old, false, rhs, values, meter)?;
                self.current.path.try_push(copy)?;
                self.phase(ADD_LEFT);
                rhs
            }
            (Update::Compound(Op::Add), Value::Text(a), Value::Text(b)) => {
                let units = values.units(a).saturating_add(values.units(b));
                meter.string(units as u64)?;
                self.current.mark = units;
                self.current.out = b.0 as usize;
                self.current.j = 0;
                self.text.clear();
                self.phase(TEXT_LEFT);
                old
            }
            (Update::Compound(Op::Add), _, _) => rhs,
            _ => old,
        };
        Ok(())
    }

    // Append or shallow-merge using the same cursor as the path copy.
    fn add_members(&mut self, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let step = self.current.path.as_mut_slice().last_mut().ok_or(crate::mem::MemError::Overflow)?;
        if let Some((member, _)) = step.next(values) {
            if matches!((step.source, step.output), (Value::Array(_), Value::Object(_))) {
                let mut buf = [0; 20];
                let key = crate::cmd::support::fmt_u64(step.pos.saturating_sub(1), &mut buf);
                meter.string(key.len() as u64)?;
                step.slot = Some(values.try_text(key, key.len() as u32)?);
            }
            step.put(member, values, meter)?;
        } else if self.current.phase == ADD_LEFT {
            step.source = self.current.cur;
            step.pos = 0;
            if let Value::Array(id) = step.source {
                step.end = values.array(id).len() as u64;
            }
            self.phase(ADD_RIGHT);
        } else {
            self.current.cur = step.output;
            self.current.path.pop();
            self.phase(RETURN);
        }
        Ok(())
    }

    fn add_chunk(&mut self, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let Value::Text(id) = self.current.cur else { return Err(crate::mem::MemError::Overflow.into()) };
        let bytes = values.text(id);
        let start = self.current.j;
        if start < bytes.len() {
            let mut end = start.saturating_add(crate::fiber::BYTE_CHUNK).min(bytes.len());
            while end > start && bytes.get(end).is_some_and(|b| b & 0xc0 == 0x80) {
                end -= 1;
            }
            let part = bytes.get(start..end).ok_or(crate::mem::MemError::Overflow)?;
            meter.charge(part.len() as u64)?;
            self.append(part)?;
            self.current.j = end;
        } else if self.current.phase == TEXT_LEFT {
            self.current.cur = Value::Text(TextId(self.current.out as u32));
            self.current.j = 0;
            self.phase(TEXT_RIGHT);
        } else {
            let units = u32::try_from(self.current.mark).map_err(|_| crate::mem::MemError::Overflow)?;
            meter.charge(self.text.len() as u64)?;
            self.current.cur = Value::Text(values.try_text(self.text.as_slice(), units)?);
            self.phase(RETURN);
        }
        Ok(())
    }
}
