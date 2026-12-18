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
                Value::Num(n) if n < 0.0 || n.trunc() != n => Value::Null,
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
