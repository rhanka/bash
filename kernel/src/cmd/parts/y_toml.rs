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
