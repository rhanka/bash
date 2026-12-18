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
    pub(super) fn queue_branch(&mut self, node: u32, meter: &Meter) -> Result<(), QueryFail> {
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

impl Eval {
    #[inline(never)]
    pub(in super::super) fn extract(&mut self, first: Option<u32>, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let phase = self.current.phase;
        let node = |id: usize| prog.nodes.as_slice().get(id).copied();
        let at = self.current.j;
        match phase {
            0 => {
                self.current.cur = self.current.input;
                self.current.j = first.unwrap_or(0) as usize;
                self.current.lists.try_push(KVec::new_in(&self.budget))?;
                self.phase(BRANCH);
            }
            BRANCH => {
                self.current.start = -1.0;
                self.current.mark = at;
                self.current.out = NONE as usize;
                match node(at) {
                    Some(Node::Comma { left, right }) => {
                        self.queue_branch(right, meter)?;
                        self.current.j = left as usize;
                    }
                    Some(Node::Pipe { left, .. }) => {
                        self.current.j = left as usize;
                        self.phase(PREFIX);
                    }
                    Some(Node::Iterate { .. }) => {
                        self.current.start = 0.0;
                        self.phase(PRODUCE);
                    }
                    _ => self.phase(SUFFIX),
                }
            }
            PREFIX | SUFFIX => {
                let selector = match node(at) {
                    Some(Node::Field { base, name }) => Some((base, Value::Text(name))),
                    Some(Node::Index { base, index }) => match node(index as usize) {
                        Some(Node::Literal(v @ (Value::Num(_) | Value::Text(_)))) => Some((base, v)),
                        _ => None,
                    },
                    Some(Node::Pipe { left, right }) if phase == PREFIX => {
                        self.current.out = left as usize;
                        self.current.j = right as usize;
                        return Ok(());
                    }
                    Some(Node::Identity) => {
                        if self.current.out != NONE as usize {
                            self.current.j = self.current.out;
                            self.current.out = NONE as usize;
                        } else {
                            self.phase(if phase == PREFIX { EXTEND } else { PRODUCE });
                        }
                        return Ok(());
                    }
                    _ => None,
                };
                if let Some((base, key)) = selector {
                    self.selector(Some(key), base, meter)?;
                    self.phase(phase);
                } else {
                    // Evaluate the entire unsupported branch once for errors.
                    self.current.path.clear();
                    self.phase(FALLBACK - 1);
                    return self.spawn(self.current.mark as u32, self.current.cur);
                }
            }
            EXTEND => {
                if let Some(key) = self.current.path.pop().and_then(|s| s.key) {
                    self.current.cur = get(values, self.current.cur, key);
                    self.current.lists.as_mut_slice().first_mut().ok_or(Overflow)?.try_push(key)?;
                } else {
                    let Some(Node::Pipe { right, .. }) = node(self.current.mark) else {
                        return Err(Overflow.into());
                    };
                    self.current.j = right as usize;
                    self.phase(BRANCH);
                }
            }
            FALLBACK => {
                meter.over(self.last_len() as u64, meter.caps.elements,
                    b"query result element", false, "maxQueryElements")?;
                self.phase(if self.last_len() == 0 { NEXT } else { PRODUCE });
                self.cut(1);
            }
            _ => return self.path_result(values, meter),
        }
        Ok(())
    }
}
