//! Syntactic path extraction. The path stack holds a reversed selector,
//! the first child list holds the common prefix of a pipe's right branches.
use super::*;
use crate::mem::MemError::Overflow;

const BRANCH: u8 = 1;
const PREFIX: u8 = 2;
const EXTEND: u8 = 3;
const SUFFIX: u8 = 4;
const FALLBACK: u8 = 5;
const PRODUCE: u8 = 6;
const MEMBER: u8 = 7;
const NEXT: u8 = 8;

impl Eval {
    fn queue_branch(&mut self, node: u32, meter: &Meter) -> Result<(), QueryFail> {
        let n = self.current.pending.len();
        self.check_slot(n, meter)?;
        meter.depth(self.stack.len().saturating_add(n) as u64 + 1)?;
        self.current.pending.try_push(node)?;
        Ok(())
    }

    // A standalone Iterate enumerates the current input, even if its
    // syntax has a base. A pipe changes that input before we get here.
    fn path_result(&mut self, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        match self.current.phase {
            PRODUCE => {
                let pos = self.current.start;
                if pos >= 0.0 {
                    let item = match self.current.cur {
                        Value::Array(id) if pos < values.array(id).len() as f64 =>
                            Some((Value::Num(pos), pos + 1.0)),
                        Value::Object(id) => values.next_key(id, pos as u64)
                            .map(|(key, after)| (Value::Text(key), after as f64)),
                        _ => None,
                    };
                    let Some((key, after)) = item else {
                        self.phase(NEXT);
                        return Ok(());
                    };
                    self.current.start = after;
                    self.selector(Some(key), NONE, meter)?;
                }
                self.check_slot(self.current.acc.len(), meter)?;
                self.acc(Value::Array(values.try_array()?))?;
                self.current.i = 0;
                self.phase(MEMBER);
            }
            MEMBER => {
                let i = self.current.i;
                let key = self.get(0, i).or_else(|| self.current.path.pop().and_then(|s| s.key));
                if let Some(key) = key {
                    let Some(&Value::Array(id)) = self.current.acc.as_slice().last() else {
                        return Err(Overflow.into());
                    };
                    meter.depth(i as u64 + 1)?;
                    meter.member(true, i)?;
                    values.try_push(id, key)?;
                    self.current.i = i.saturating_add(1);
                } else {
                    self.phase(if self.current.start < 0.0 { NEXT } else { PRODUCE });
                }
            }
            NEXT => match self.current.pending.pop() {
                Some(node) => {
                    self.current.j = node as usize;
                    self.phase(BRANCH);
                }
                None => self.phase(DONE),
            },
            _ => return Err(Overflow.into()),
        }
        Ok(())
    }
}
