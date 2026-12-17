//! L15b-2 S5. Stage TOML directly from the ordered query arena.
use super::y_format::Doc;
use crate::cmd::jq_core::{emit::{number, put}, json, ArrayId, ObjectId, QueryFail, TextId, Value};
use crate::fiber::BYTE_CHUNK;
use crate::mem::{Budget, KChunks, KString, KVec};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind { Root, Section, Element, Inline }

// The prefix of the ordered key view holds deferred sections in encounter order.
struct Table {
    id: ObjectId,
    kind: Kind,
    keys: KVec<TextId>,
    next: usize,
    deferred: usize,
    rows: bool,
}

enum Task {
    Open(ObjectId, Kind, usize),
    Rows(Table, usize),
    Children(Table),
    Tables(ArrayId, usize),
    PopPath,
    Header(usize, bool),
    Key(TextId, usize),
    Text(TextId, usize, bool),
    Value(Value),
    Array(ArrayId, usize),
    Bytes(&'static [u8]),
    Finish,
}

pub(crate) struct TomlWriter {
    tasks: KVec<Task>,
    path: KVec<TextId>,
    number: KString,
    depth: u64,
    blank: bool,
    started: bool,
}

impl TomlWriter {
    pub(crate) fn new(budget: &Budget) -> Self {
        Self {
            tasks: KVec::new_in(budget), path: KVec::new_in(budget),
            number: KString::new_in(budget), depth: 0, blank: false, started: false,
        }
    }

    // A key may need quotes because of its last byte. Decide before emitting any of it.
    fn key(&mut self, id: TextId, at: usize, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
        doc.meter.string(doc.values.units(id) as u64)?;
        let bytes = doc.values.text(id);
        let end = at.saturating_add(BYTE_CHUNK).min(bytes.len());
        doc.meter.charge(end.saturating_sub(at) as u64)?;
        let part = bytes.get(at..end).unwrap_or_default();
        if part.is_empty() || !part.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
            self.quote(id, doc, out)?;
        } else if end < bytes.len() {
            self.tasks.try_push(Task::Key(id, end))?;
        } else {
            self.tasks.try_push(Task::Text(id, 0, false))?;
        }
        Ok(())
    }

    fn quote(&mut self, id: TextId, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
        doc.meter.string(doc.values.units(id) as u64)?;
        put(out, doc.meter, b"\"")?;
        self.tasks.try_push(Task::Text(id, 0, true))?;
        Ok(())
    }

    // TOML basic strings also escape DEL. Copy a plain run and at most one escape per tick.
    fn text(&mut self, id: TextId, at: usize, quoted: bool, doc: &mut Doc<'_>, out: &mut KChunks)
        -> Result<(), QueryFail> {
        let bytes = doc.values.text(id);
        let end = at.saturating_add(BYTE_CHUNK).min(bytes.len());
        let part = bytes.get(at..end).unwrap_or_default();
        doc.meter.charge(part.len() as u64)?;
        let mut next = end;
        if let Some(i) = part.iter().position(|b| b.is_ascii_control() || matches!(b, 0xed | b'"' | b'\\')) {
            put(out, doc.meter, part.get(..i).unwrap_or_default())?;
            next = at + i + 1;
            if let Some(&0xed) = part.get(i) {
                // Isolated UTF-16 surrogates in the arena cannot be emitted as UTF-8.
                let (cp, len) = crate::cmd::jq_core::value::scalar(bytes, at + i);
                next = at + i + len;
                let encoded = bytes.get(at + i..next).unwrap_or_default();
                put(out, doc.meter, if (0xd800..0xe000).contains(&cp) { "�".as_bytes() } else { encoded })?;
            } else if let Some(&b) = part.get(i) {
                let digit = |n: u8| if n < 10 { b'0' + n } else { b'a' + (n - 10) };
                let hex = [b'\\', b'u', b'0', b'0', digit(b >> 4), digit(b & 15)];
                put(out, doc.meter, match b {
                    b'\n' => b"\\n", b'\r' => b"\\r", b'\t' => b"\\t",
                    8 => b"\\b", 12 => b"\\f", b'"' => b"\\\"", b'\\' => b"\\\\",
                    _ => &hex,
                })?;
            }
        } else {
            put(out, doc.meter, part)?;
        }
        if next < bytes.len() {
            self.tasks.try_push(Task::Text(id, next, quoted))?;
        } else if quoted {
            put(out, doc.meter, b"\"")?;
        }
        Ok(())
    }
}
