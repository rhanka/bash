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
const VISIT: u8 = 9;
const TAIL: u8 = 10;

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
    fn path_result(&mut self, recursive: bool, values: &mut Values, meter: &mut Meter)
        -> Result<(), QueryFail> {
        match self.current.phase {
            PRODUCE | VISIT => {
                let pos = self.current.start;
                if self.current.phase == PRODUCE && pos >= 0.0 {
                    let item = match self.current.cur {
                        Value::Array(id) if pos < values.array(id).len() as f64 =>
                            Some((Value::Num(pos), pos + 1.0)),
                        Value::Object(id) => values.next_key(id, pos as u64)
                            .map(|(key, after)| (Value::Text(key), after as f64)),
                        _ => None,
                    };
                    let Some((key, after)) = item else {
                        // Resume at the next sibling after a subtree, one level per poll.
                        if let Some(parent) = self.current.path.pop() {
                            self.current.cur = parent.source;
                            self.current.start = parent.pos as f64;
                        } else {
                            self.phase(NEXT);
                        }
                        return Ok(());
                    };
                    self.selector(Some(key), NONE, meter)?;
                    if recursive {
                        let edge = self.current.path.as_mut_slice().last_mut().ok_or(Overflow)?;
                        edge.source = self.current.cur;
                        edge.pos = after as u64;
                        self.current.cur = get(values, edge.source, key);
                        self.current.start = 0.0;
                    } else {
                        self.current.start = after;
                    }
                }
                self.check_slot(self.current.acc.len(), meter)?;
                self.acc(Value::Array(values.try_array()?))?;
                self.current.i = 0;
                self.phase(MEMBER);
            }
            MEMBER => {
                let i = self.current.i;
                // Descent keeps its edges in root-first order across results.
                let key = self.get(0, i).or_else(|| {
                    if recursive {
                        self.current.path.as_slice().get(i.checked_sub(self.len(0))?)?.key
                    } else {
                        self.current.path.pop()?.key
                    }
                });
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
                    Some(Node::Pipe { left, right }) => {
                        // A static tail joins the path without reading any values.
                        // Other tails need the value produced by the left side.
                        self.current.out = left as usize;
                        self.current.j = right as usize;
                        self.phase(TAIL);
                    }
                    Some(Node::Recurse) => {
                        self.current.start = 0.0;
                        self.phase(VISIT);
                    }
                    Some(Node::Iterate { .. }) => {
                        self.current.start = 0.0;
                        self.phase(PRODUCE);
                    }
                    _ => self.phase(SUFFIX),
                }
            }
            PREFIX | SUFFIX | TAIL => {
                let selector = match node(at) {
                    Some(Node::Field { base, name }) => Some((base, Value::Text(name))),
                    Some(Node::Index { base, index }) => match node(index as usize) {
                        Some(Node::Literal(v @ (Value::Num(_) | Value::Text(_)))) => Some((base, v)),
                        _ => None,
                    },
                    Some(Node::Pipe { left, right }) => {
                        self.current.out = left as usize;
                        self.current.j = right as usize;
                        return Ok(());
                    }
                    Some(Node::Identity) => {
                        if self.current.out != NONE as usize {
                            self.current.j = self.current.out;
                            self.current.out = NONE as usize;
                            if phase == TAIL { self.phase(SUFFIX) }
                        } else {
                            self.phase(if phase == PREFIX { EXTEND } else { PRODUCE });
                        }
                        return Ok(());
                    }
                    _ => None,
                };
                if let Some((base, key)) = selector {
                    self.selector(Some(key), base, meter)?;
                    if phase == PREFIX {
                        if let Some(Node::Field { name, .. }) = node(at) {
                            self.current.path.as_mut_slice().last_mut().ok_or(Overflow)?.slot = Some(name);
                        }
                    }
                    self.phase(phase);
                } else if phase == TAIL {
                    self.current.path.clear();
                    self.current.j = self.current.out;
                    self.current.out = NONE as usize;
                    self.phase(PREFIX);
                } else {
                    // Evaluate the entire unsupported branch once for errors.
                    self.current.path.clear();
                    self.phase(FALLBACK - 1);
                    return self.spawn(self.current.mark as u32, self.current.cur);
                }
            }
            EXTEND => {
                if let Some(step) = self.current.path.pop() {
                    let key = step.key.ok_or(Overflow)?;
                    self.current.cur = match step.slot {
                        Some(name) => self.field_of(values, self.current.cur, name, meter)?,
                        None => get(values, self.current.cur, key),
                    };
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
            _ => return self.path_result(matches!(node(self.current.mark), Some(Node::Recurse)), values, meter),
        }
        Ok(())
    }
}
