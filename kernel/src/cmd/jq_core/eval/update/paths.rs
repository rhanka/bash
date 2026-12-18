//! Path calls (§5.6). One argument, component or copied member per continuation.
use super::*;
use crate::mem::MemError::Overflow;

fn diagnostic(values: &Values, detail: &[u8]) -> QueryFail {
    build(values.budget(), |p| p.bytes(detail))
}

// String paths iterate Unicode scalars, including paired UTF-16 units.
fn component(path: Value, at: &mut usize, values: &mut Values, bad: &[u8])
    -> Result<Option<Value>, QueryFail> {
    let key = match path {
        Value::Array(id) => {
            let Some(&v) = values.array(id).get(*at) else { return Ok(None) };
            *at = at.checked_add(1).ok_or(Overflow)?;
            v
        }
        Value::Text(id) => {
            let text = values.text(id);
            if *at >= text.len() { return Ok(None) }
            let (cp, len) = scalar(text, *at);
            let end = at.checked_add(len).ok_or(Overflow)?;
            let mut bytes = [0; 4];
            let part = bytes.get_mut(..len).ok_or(Overflow)?;
            part.copy_from_slice(text.get(*at..end).ok_or(Overflow)?);
            *at = end;
            Value::Text(values.try_text(part, 1 + u32::from(cp > 0xffff))?)
        }
        _ => return Err(diagnostic(values, bad)),
    };
    Ok(Some(key))
}

impl Eval {
    #[inline(never)]
    pub(in super::super) fn get_path(&mut self, first: Option<u32>, values: &mut Values,
        meter: &Meter) -> Result<(), QueryFail> {
        let Some(node) = first else { return self.emit(Value::Null) };
        if self.current.phase == 0 {
            self.current.cur = self.current.input;
            return self.spawn(node, self.current.input);
        }
        let Some(path) = self.last(self.current.j) else {
            self.phase(DONE);
            return Ok(());
        };
        if let Some(key) = component(path, &mut self.current.i, values, b"l is not iterable")? {
            meter.depth(self.current.mark as u64 + 1)?;
            self.current.mark = self.current.mark.saturating_add(1);
            self.current.cur = match key {
                Value::Num(n) if n < 0.0 || crate::num::f64_trunc(n) != n => Value::Null,
                _ => get(values, self.current.cur, key),
            };
        } else {
            self.check_slot(self.current.acc.len(), meter)?;
            self.acc(self.current.cur)?;
            self.current.cur = self.current.input;
            self.current.j = self.current.j.saturating_add(1);
            self.current.i = 0;
            self.current.mark = 0;
        }
        Ok(())
    }
}

impl Eval {
    // Save the old container and its copy cursor. Descending never changes
    // the source, even when the replacement value is the input itself.
    fn descend(&mut self, key: Value, source: Value, values: &mut Values, meter: &Meter)
        -> Result<bool, QueryFail> {
        let len = self.current.path.len();
        meter.depth(self.stack.len().saturating_add(len) as u64 + 1)?;
        self.check_slot(len, meter)?;
        let mut step = Step::new(Some(key));
        if !step.open(source, true, Value::Null, values, meter)? { return Ok(false) }
        self.current.path.try_push(step)?;
        self.current.cur = get(values, source, key);
        Ok(true)
    }

    // Rebuild from leaf to root. Missing is the splice marker for deletion.
    fn rebuild(&mut self, values: &mut Values, meter: &mut Meter) -> Result<bool, QueryFail> {
        let Some(step) = self.current.path.as_mut_slice().last_mut() else { return Ok(true) };
        if let Some((old, selected)) = step.next(values) {
            let value = if selected { self.current.cur } else { old };
            if value != Value::Missing { step.put(value, values, meter)? }
        } else {
            self.current.cur = step.output;
            self.current.path.pop();
        }
        Ok(false)
    }

    #[inline(never)]
    pub(in super::super) fn set_path(&mut self, args: super::super::super::query::Args,
        prog: &Program, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        if args.len < 2 { return self.emit(Value::Null) }
        let entries = prog.entries.as_slice();
        let first = entries.get(args.first as usize).ok_or(Overflow)?;
        let input = self.current.input;
        match self.current.phase {
            0 => return self.spawn(first.value, input),
            1 => {
                let Some(Value::Array(path)) = self.last(0) else {
                    return Err(diagnostic(values, b"path must be an array"));
                };
                self.current.mark = path.0 as usize;
                self.cut(0);
                self.phase(2);
            }
            2 => {
                // Reject invalid components before requesting the value filter.
                let path = ArrayId(self.current.mark as u32);
                if let Some(&key) = values.array(path).get(self.current.i) {
                    meter.depth(self.stack.len().saturating_add(self.current.i) as u64 + 1)?;
                    match key {
                        Value::Num(n) => {
                            let size = if n >= 0.0 && n.is_finite() && n == crate::num::f64_trunc(n) {
                                (n as u64).saturating_add(1)
                            } else { u64::MAX };
                            meter.over(size, meter.caps.array, b"query array index", false, "maxArrayElements")?;
                        }
                        Value::Text(_) => {}
                        _ => return Err(diagnostic(values, b"path components must be strings or integers")),
                    }
                    self.current.i = self.current.i.saturating_add(1);
                    return Ok(());
                }
                self.current.cur = input;
                return self.spawn(entries.get(first.link as usize).ok_or(Overflow)?.value, input);
            }
            3 => {
                let path = ArrayId(self.current.mark as u32);
                let Some(&key) = values.array(path).get(self.current.path.len()) else {
                    self.current.cur = self.first_update_result(meter)?;
                    self.phase(4);
                    return Ok(());
                };
                let source = match (self.current.cur, key) {
                    (Value::Object(_), Value::Num(_)) =>
                        return Err(diagnostic(values, b"Cannot index object with number")),
                    (Value::Array(_), Value::Text(_)) =>
                        return Err(diagnostic(values, b"Cannot index array with string")),
                    (base, Value::Num(_)) => {
                        if matches!(base, Value::Array(_)) { base } else { Value::Null }
                    }
                    (base @ Value::Object(_), Value::Text(_)) => base,
                    (_, Value::Text(_)) => Value::Object(values.try_object()?),
                    _ => return Err(Overflow.into()),
                };
                if !self.descend(key, source, values, meter)? {
                    self.current.cur = source;
                    self.phase(4);
                }
            }
            _ => if self.rebuild(values, meter)? { return self.emit(self.current.cur) },
        }
        Ok(())
    }
}

impl Eval {
    // Omit absent keys instead of creating them. A final delpaths index
    // uses splice's clamped start, whereas del checks the offset first.
    fn delete_key(&mut self, key: Value, leaf: bool, splice: bool, values: &mut Values,
        meter: &Meter) -> Result<bool, QueryFail> {
        let source = self.current.cur;
        let key = match (source, key) {
            (Value::Object(id), Value::Text(k)) if values.object_get(id, k).is_some() => key,
            (Value::Array(id), Value::Num(n)) => {
                let len = values.array(id).len() as f64;
                let index = if !leaf && splice {
                    if crate::num::f64_trunc(n) != n { return Ok(false) }
                    n
                } else if splice {
                    let n = crate::num::f64_trunc(n);
                    if n < 0.0 { (len + n).max(0.0) } else { n }
                } else if n < 0.0 { len + n } else { n };
                if !(0.0..len).contains(&index) { return Ok(false) }
                Value::Num(crate::num::f64_trunc(index))
            }
            _ => return Ok(false),
        };
        if !self.descend(key, source, values, meter)? { return Ok(false) }
        if leaf { self.current.cur = Value::Missing }
        Ok(true)
    }

    #[inline(never)]
    pub(in super::super) fn delete_paths(&mut self, first: Option<u32>, values: &mut Values,
        meter: &mut Meter) -> Result<(), QueryFail> {
        let root = self.current.input;
        let Some(node) = first else { return self.emit(root) };
        if self.current.phase == 0 {
            self.current.mark = usize::MAX;
            return self.spawn(node, root);
        }
        let paths = match self.last(0) {
            Some(Value::Array(id)) => values.array(id),
            Some(Value::Null) => return Err(diagnostic(values, b"Cannot read properties of null (reading 'sort')")),
            None => return Err(diagnostic(values, b"Cannot read properties of undefined (reading 'sort')")),
            _ => return Err(diagnostic(values, b"h.sort is not a function or its return value is not iterable")),
        };
        // Visit depths in descending order without sorting or mutating the
        // caller's array. Each pass finds the next lower occupied depth.
        let Some(&path) = paths.get(self.current.j) else {
            if self.current.out == 0 { return self.emit(root) }
            self.current.mark = self.current.out;
            self.current.out = 0;
            self.current.j = 0;
            return Ok(());
        };
        let (depth, end) = match path {
            Value::Array(id) => (values.array(id).len(), values.array(id).len()),
            Value::Text(id) => (values.units(id), values.text(id).len()),
            Value::Null => return Err(diagnostic(values, b"Cannot read properties of null (reading 'length')")),
            _ => return Err(diagnostic(values, b"n is not iterable")),
        };
        match self.current.phase {
            1 => {
                let rank = depth.checked_add(1).ok_or(Overflow)?;
                if rank == self.current.mark {
                    self.current.cur = root;
                    self.current.i = 0;
                    self.phase(2);
                    return Ok(());
                }
                if rank < self.current.mark { self.current.out = self.current.out.max(rank) }
            }
            2 => {
                if let Some(key) = component(path, &mut self.current.i, values, b"n is not iterable")? {
                    let leaf = self.current.i == end;
                    if self.delete_key(key, leaf, true, values, meter)? {
                        if leaf { self.phase(3) }
                        return Ok(());
                    }
                    self.current.path.clear();
                } else {
                    self.current.input = Value::Null;
                }
            }
            _ => {
                if !self.rebuild(values, meter)? { return Ok(()) }
                self.current.input = self.current.cur;
            }
        }
        self.phase(1);
        self.current.j = self.current.j.saturating_add(1);
        Ok(())
    }
}

const SEGMENT: u8 = 1;
const CHAIN: u8 = 2;
const ACCESS: u8 = 3;
const DYNAMIC: u8 = 4;
const REBUILD: u8 = 5;
const PIPE_BASE: u8 = 6;
const PIPE_KEY: u8 = 7;

impl Eval {
    // A pipe starts a new segment. Within one field/index chain collect
    // nodes outside in, then take each key on the way down to the leaf.
    #[inline(never)]
    pub(in super::super) fn delete(&mut self, first: Option<u32>, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let input = self.current.input;
        let Some(first) = first else { return self.emit(input) };
        let node = |id: usize| prog.nodes.as_slice().get(id).copied();
        let pending = self.current.pending.len();
        let at = self.current.j;
        match self.current.phase {
            0 => {
                self.current.cur = input;
                self.current.j = first as usize;
                self.phase(SEGMENT);
            }
            SEGMENT => match node(at) {
                Some(Node::Pipe { left, right }) => {
                    self.queue_branch(right, meter)?;
                    self.current.j = left as usize;
                }
                Some(Node::Identity) if pending > 0 => {
                    self.current.j = self.current.pending.pop().ok_or(Overflow)? as usize;
                }
                Some(Node::Field { base, .. } | Node::Index { base, .. }) if pending > 0 && base != 0 => {
                    // A chained pipe head reads its full base, but writes
                    // its terminal key directly into this segment's input.
                    self.phase(PIPE_BASE - 1);
                    return self.spawn(base, self.current.cur);
                }
                Some(Node::Identity | Node::Iterate { .. }) if pending == 0 => {
                    self.current.cur = match (node(at), self.current.cur) {
                        (Some(Node::Identity), _) => Value::Null,
                        (_, Value::Array(_)) => Value::Array(values.try_array()?),
                        (_, Value::Object(_)) => Value::Object(values.try_object()?),
                        (_, v) => v,
                    };
                    self.phase(REBUILD);
                }
                _ => {
                    self.current.mark = pending;
                    self.phase(CHAIN);
                }
            },
            PIPE_BASE | PIPE_KEY => {
                let base = self.get(0, 0).unwrap_or(Value::Null);
                let key = match node(at) {
                    Some(Node::Field { name, .. }) => {
                        self.field_of(values, base, name, meter)?;
                        Value::Text(name)
                    }
                    Some(Node::Index { index, .. }) if self.current.phase == PIPE_BASE =>
                        return self.spawn(index, base),
                    Some(Node::Index { .. }) => self.last(0).unwrap_or(Value::Null),
                    _ => return Err(Overflow.into()),
                };
                let child = get(values, base, key);
                self.cut(0);
                let source = self.current.cur;
                if child == Value::Null || !self.descend(key, source, values, meter)? {
                    return self.emit(input);
                }
                self.current.cur = child;
                self.current.j = self.current.pending.pop().ok_or(Overflow)? as usize;
                self.phase(SEGMENT);
            }
            CHAIN => match node(at) {
                Some(Node::Field { base, .. } | Node::Index { base, .. }) => {
                    self.queue_branch(at as u32, meter)?;
                    self.current.j = base as usize;
                }
                Some(Node::Identity) if pending > self.current.mark => self.phase(ACCESS),
                // An unsupported tail leaves its input intact. A prior pipe head
                // still writes that value back through its own terminal key.
                _ => self.phase(REBUILD),
            },
            ACCESS | DYNAMIC => {
                let key = if self.current.phase == DYNAMIC {
                    self.first_update_result(meter)?
                } else {
                    let id = self.current.pending.pop().ok_or(Overflow)?;
                    match node(id as usize) {
                        Some(Node::Field { name, .. }) => {
                            if pending > 1 {
                                self.field_of(values, self.current.cur, name, meter)?;
                            }
                            Value::Text(name)
                        }
                        Some(Node::Index { index, .. }) => {
                            let base = if pending == 1 { input } else { self.current.cur };
                            return self.spawn(index, base);
                        }
                        _ => return Err(Overflow.into()),
                    }
                };
                let left = self.current.pending.len();
                if !self.delete_key(key, left == 0, false, values, meter)? || left == 0 {
                    self.phase(REBUILD);
                } else if left == self.current.mark {
                    self.current.j = self.current.pending.pop().ok_or(Overflow)? as usize;
                    self.phase(SEGMENT);
                } else {
                    self.phase(ACCESS);
                }
            }
            _ => if self.rebuild(values, meter)? { return self.emit(self.current.cur) },
        }
        Ok(())
    }
}
