//! L15b-2 X4. Bind document keys in the same arena as the X3 value scanner.
use super::y_format::Doc;
use super::y_toml_value::{Scan, Scanner, REDEFINED};
use crate::cmd::jq_core::{ObjectId, QueryFail, TextId, Value};
use crate::cmd::support;
use crate::mem::{Budget, KBytes, KMap, KVec, MemError};

type Result<T> = core::result::Result<T, QueryFail>;

#[derive(Clone, Copy)]
struct Table {
    id: ObjectId,
    depth: u64,
}

// Only tables created by the document reader can be extended. In particular,
// inline objects and dates look like objects in the arena but remain sealed.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Implicit,
    Dotted,
    Explicit,
    Element,
}

struct Tables(KMap<ObjectId, Kind>);

impl Tables {
    fn create(&mut self, kind: Kind, doc: &mut Doc<'_>) -> Result<ObjectId> {
        let id = doc.values.try_object()?;
        self.0.try_insert(id, kind)?;
        Ok(id)
    }

    // A header traverses the newest element of every enclosing array of
    // tables. A literal array, even one containing objects, cannot be extended.
    fn descend(&mut self, parent: Table, key: TextId, kind: Kind, doc: &mut Doc<'_>)
        -> Result<Option<Table>> {
        use Kind::*;
        doc.meter.charge(1)?;
        let prev = doc.values.object_get(parent.id, key);
        let mut depth = parent.depth.checked_add(1).ok_or(MemError::Overflow)?;
        doc.meter.depth(depth)?;
        if kind == Element || matches!(prev, Some(Value::Array(_))) {
            if !matches!(kind, Implicit | Element) { return Ok(None); }
            depth = depth.checked_add(1).ok_or(MemError::Overflow)?;
            doc.meter.depth(depth)?;
            let array = match prev {
                None => {
                    doc.meter.member(false, doc.values.object_len(parent.id))?;
                    let a = doc.values.try_array()?;
                    doc.values.try_set(parent.id, key, Value::Array(a))?;
                    a
                }
                Some(Value::Array(a)) => {
                    let Some(&Value::Object(id)) = doc.values.array(a).last() else { return Ok(None) };
                    if self.0.get(&id) != Some(&Element) { return Ok(None); }
                    if kind == Implicit { return Ok(Some(Table { id, depth })); }
                    a
                }
                _ => return Ok(None),
            };
            doc.meter.member(true, doc.values.array(array).len())?;
            let id = self.create(Element, doc)?;
            doc.values.try_push(array, Value::Object(id))?;
            return Ok(Some(Table { id, depth }));
        }
        let id = match prev {
            None => {
                doc.meter.member(false, doc.values.object_len(parent.id))?;
                let child = self.create(kind, doc)?;
                doc.values.try_set(parent.id, key, Value::Object(child))?;
                child
            }
            Some(Value::Object(child)) => {
                match (self.0.get(&child), kind) {
                    (Some(Implicit), Explicit) => { self.0.try_insert(child, Explicit)?; }
                    (Some(_), Implicit) | (Some(Dotted), Dotted) => {}
                    _ => return Ok(None),
                }
                child
            }
            _ => return Ok(None),
        };
        Ok(Some(Table { id, depth }))
    }
}

// X3 supplies the error position. Locate and render its three-line excerpt
// incrementally so a long prefix, line or caret cannot monopolize a poll.
enum Phase { Locate, Label, Line, Caret }

struct Excerpt {
    pos: usize,
    at: usize,
    prev: usize,
    start: usize,
    line: u64,
    number: u64,
    width: usize,
    spaces: u64,
    phase: Phase,
    out: KBytes,
}

impl Excerpt {
    fn new(pos: usize, reason: &[u8], doc: &mut Doc<'_>) -> Result<Self> {
        let mut e = Self {
            pos, at: 0, prev: 0, start: 0, line: 1, number: 1, width: 0,
            spaces: 0, phase: Phase::Locate, out: KBytes::new_in(doc.values.budget()),
        };
        e.put(b"Invalid TOML document: ", doc)?;
        e.put(reason, doc)?;
        e.put(b"\n\n", doc)?;
        Ok(e)
    }

    fn put(&mut self, bytes: &[u8], doc: &mut Doc<'_>) -> Result<()> {
        doc.meter.string(self.out.len() as u64 + bytes.len() as u64)?;
        self.out.try_extend_from_slice(bytes)?;
        Ok(())
    }

    fn finish(&mut self, doc: &Doc<'_>) -> QueryFail {
        let blank = KBytes::new_in(doc.values.budget());
        QueryFail::Parse(core::mem::replace(&mut self.out, blank))
    }

    fn step(&mut self, src: &[u8], doc: &mut Doc<'_>) -> Result<()> {
        use Phase::*;
        let rest = src.get(self.at..).ok_or(MemError::Overflow)?;
        let empty = rest.is_empty() || rest.starts_with(b"\n") || rest.starts_with(b"\r\n");
        match self.phase {
            Locate if self.at < self.pos => {
                let prefix = src.get(self.at..self.pos).ok_or(MemError::Overflow)?;
                if prefix.first() == Some(&b'\n') {
                    self.at += 1;
                    self.prev = self.start;
                    self.start = self.at;
                    self.line += 1;
                    self.spaces = 0;
                } else {
                    let n = support::utf8::next_char_len(prefix.get(..4).unwrap_or(prefix));
                    self.spaces += if n == 4 { 2 } else { 1 };
                    self.at += n;
                }
            }
            Locate => {
                let prev = src.get(self.prev..self.start).ok_or(MemError::Overflow)?;
                let show = !matches!(prev, b"" | b"\n" | b"\r\n");
                self.at = if show { self.prev } else { self.start };
                self.number = self.line - u64::from(show);
                self.width = support::fmt_u64(self.line + 1, &mut [0; 20]).len();
                self.spaces += self.width as u64 + 3;
                self.phase = Label;
            }
            Label if self.number > self.line && empty => {
                return Err(self.finish(doc));
            }
            Label => {
                let mut buf = [0; 20];
                let digits = support::fmt_u64(self.number, &mut buf);
                self.put(digits, doc)?;
                if digits.len() < self.width { self.put(b" ", doc)?; }
                self.put(b":  ", doc)?;
                self.phase = Line;
            }
            Line if !empty => {
                self.put(rest.get(..1).ok_or(MemError::Overflow)?, doc)?;
                self.at += 1;
            }
            Line => {
                self.put(b"\n", doc)?;
                if self.number > self.line {
                    return Err(self.finish(doc));
                }
                self.at += if rest.starts_with(b"\r\n") { 2 } else { usize::from(!rest.is_empty()) };
                self.phase = if self.number == self.line { Caret } else { Label };
                self.number += 1;
            }
            Caret if self.spaces > 0 => {
                self.put(b" ", doc)?;
                self.spaces -= 1;
            }
            Caret => {
                self.put(b"^\n", doc)?;
                self.phase = Label;
            }
        }
        Ok(())
    }
}
