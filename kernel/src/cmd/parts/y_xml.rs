//! L15b-2 X1. XML events feed the invocation's ordered jq arena directly.
use super::y_format::Doc;
use crate::cmd::jq_core::{json, ObjectId, QueryFail, TextId, Value};
use crate::fiber::BYTE_CHUNK;
use crate::mem::{Budget, KBytes, KVec, MemError};

type Result<T> = core::result::Result<T, QueryFail>;

fn invalid(doc: &mut Doc<'_>) -> QueryFail {
    let detail = b"Invalid XML document";
    if let Err(fail) = doc.meter.charge(detail.len() as u64)
        .and_then(|_| doc.meter.string(detail.len() as u64)) {
        return fail;
    }
    json::build(doc.values.budget(), |p| p.bytes(detail))
}

/// Count UTF-16 units during collection. Remember the end of the last
/// non-space scalar so that closing a mixed element needs no reverse scan.
struct Text {
    bytes: KBytes,
    units: u64,
    end: usize,
    kept: u64,
}

impl Text {
    fn new(budget: &Budget) -> Self {
        Self { bytes: KBytes::new_in(budget), units: 0, end: 0, kept: 0 }
    }

    fn clear(&mut self) {
        self.bytes.clear();
        self.units = 0;
        self.end = 0;
        self.kept = 0;
    }

    fn push(&mut self, src: &[u8], trim: bool, doc: &mut Doc<'_>) -> Result<usize> {
        let head = src.get(..4).unwrap_or(src);
        let ch = head.utf8_chunks().next().and_then(|c| c.valid().chars().next())
            .ok_or_else(|| invalid(doc))?;
        let space = trim && (ch.is_whitespace() || ch == '\u{feff}');
        if !space || self.end != 0 {
            self.units += ch.len_utf16() as u64;
            doc.meter.string(self.units)?;
            self.bytes.try_extend_from_slice(src.get(..ch.len_utf8()).ok_or(MemError::Overflow)?)?;
            if !space {
                self.end = self.bytes.len();
                self.kept = self.units;
            }
        }
        Ok(ch.len_utf8())
    }

    fn intern(&self, doc: &mut Doc<'_>) -> Result<TextId> {
        // Values copies a new payload and its lookup key in one arena operation.
        doc.meter.charge(2 * self.end as u64)?;
        let bytes = self.bytes.get(..self.end).ok_or(MemError::Overflow)?;
        let units = u32::try_from(self.kept).map_err(|_| MemError::Overflow)?;
        Ok(doc.values.try_text(bytes, units)?)
    }
}

struct Element {
    name: TextId,
    text: Text,
    children: Option<ObjectId>,
    attributes: KVec<(TextId, TextId)>,
}

impl Element {
    fn new(name: TextId, budget: &Budget) -> Self {
        Self {
            name, text: Text::new(budget), children: None,
            attributes: KVec::new_in(budget),
        }
    }

    fn object(&mut self, doc: &mut Doc<'_>, depth: usize) -> Result<ObjectId> {
        if let Some(id) = self.children { return Ok(id); }
        doc.meter.depth(depth as u64 + 1)?;
        let id = doc.values.try_object()?;
        self.children = Some(id);
        Ok(id)
    }
}

/// XML elements never produce arrays directly. An existing array therefore
/// already holds earlier siblings. Replacing the first slot preserves order.
fn attach(parent: ObjectId, key: TextId, value: Value, depth: usize, doc: &mut Doc<'_>) -> Result<()> {
    doc.meter.charge(1)?;
    let array = match doc.values.object_get(parent, key) {
        None => {
            doc.meter.member(false, 0)?;
            return Ok(doc.values.try_set(parent, key, value)?);
        }
        Some(Value::Array(id)) => {
            doc.meter.member(true, doc.values.array(id).len())?;
            id
        }
        Some(first) => {
            doc.meter.depth(depth as u64 + 1)?;
            doc.meter.member(true, 0)?;
            doc.meter.member(true, 1)?;
            let id = doc.values.try_array()?;
            doc.values.try_push(id, first)?;
            doc.values.try_set(parent, key, Value::Array(id))?;
            id
        }
    };
    Ok(doc.values.try_push(array, value)?)
}
