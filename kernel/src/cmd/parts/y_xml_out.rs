//! L15b-2 X2. XML output from the shared yq arena.
use super::y_format::Doc;
use crate::cmd::jq_core::{emit::{number, put}, json, value::scalar, ArrayId, ObjectId, QueryFail, TextId, Value};
use crate::cmd::support::fmt_u64;
use crate::fiber::BYTE_CHUNK;
use crate::mem::{Budget, KChunks, KString, KVec, MemError};

type Result<T = ()> = core::result::Result<T, QueryFail>;

#[derive(Clone, Copy)]
enum Name {
    Key(TextId),
    Index(usize),
}

fn escape(cp: u32, escaped: bool) -> Option<&'static [u8]> {
    Some(match cp {
        0xd800..=0xdfff => "�".as_bytes(),
        _ if !escaped => return None,
        38 => b"&amp;",
        60 => b"&lt;",
        62 => b"&gt;",
        34 => b"&quot;",
        39 => b"&apos;",
        _ => return None,
    })
}

fn error(doc: &mut Doc<'_>, detail: &[u8]) -> Result {
    doc.meter.charge(detail.len() as u64)?;
    doc.meter.string(detail.len() as u64)?;
    Err(json::build(doc.values.budget(), |p| p.bytes(detail)))
}

enum Task {
    Bytes(&'static [u8]),
    Indent(usize),
    Text(TextId, usize, bool),
    Index(usize),
    Scalar(Value),
    Units(TextId, usize, usize),
}

pub(crate) struct XmlWriter {
    tasks: KVec<Task>,
    number: KString,
}

impl XmlWriter {
    pub(crate) fn new(budget: &Budget) -> Self {
        Self { tasks: KVec::new_in(budget), number: KString::new_in(budget) }
    }

    fn push(&mut self, task: Task) -> Result {
        Ok(self.tasks.try_push(task)?)
    }

    fn name(&mut self, name: Name) -> Result {
        self.push(match name {
            Name::Index(n) => Task::Index(n),
            Name::Key(id) => Task::Text(id, 0, false),
        })
    }

    // Copy ordinary spans directly. Keep both the scan and each append bounded.
    fn text(&mut self, id: TextId, mut pos: usize, escaped: bool, doc: &mut Doc<'_>, out: &mut KChunks) -> Result {
        let src = doc.values.text(id);
        let end = pos.saturating_add(BYTE_CHUNK).min(src.len());
        doc.meter.charge(end.saturating_sub(pos) as u64)?;
        let mut start = pos;
        while pos < end {
            let (cp, width) = scalar(src, pos);
            if let Some(entity) = escape(cp, escaped) {
                put(out, doc.meter, src.get(start..pos).ok_or(MemError::Overflow)?)?;
                put(out, doc.meter, entity)?;
                start = pos + width;
            }
            pos += width;
        }
        put(out, doc.meter, src.get(start..pos).ok_or(MemError::Overflow)?)?;
        if pos < src.len() { self.push(Task::Text(id, pos, escaped))?; }
        Ok(())
    }

    // JS string enumeration indexes UTF-16 units. Isolated halves render as U+FFFD.
    fn units(&mut self, id: TextId, at: usize, index: usize, doc: &mut Doc<'_>, out: &mut KChunks) -> Result {
        let src = doc.values.text(id);
        if at >= src.len() { return Ok(()); }
        let (cp, width) = scalar(src, at);
        let bytes = src.get(at..at + width).ok_or(MemError::Overflow)?;
        let count = 1 + usize::from(cp > 0xffff);
        for i in index..index + count {
            let mut buf = [0; 20];
            let name = fmt_u64(i as u64, &mut buf);
            put(out, doc.meter, b"<")?;
            put(out, doc.meter, name)?;
            put(out, doc.meter, b">")?;
            put(out, doc.meter, if count == 2 { "�".as_bytes() } else { escape(cp, true).unwrap_or(bytes) })?;
            put(out, doc.meter, b"</")?;
            put(out, doc.meter, name)?;
            put(out, doc.meter, if doc.options.flags.compact { b">" } else { b">\n" })?;
        }
        self.push(Task::Units(id, at + width, index + count))
    }

    fn emit(&mut self, task: Task, doc: &mut Doc<'_>, out: &mut KChunks) -> Result {
        use Task::*;
        match task {
            Bytes(bytes) => put(out, doc.meter, bytes),
            Index(i) => put(out, doc.meter, fmt_u64(i as u64, &mut [0; 20])),
            Indent(n) => {
                let len = n.min(BYTE_CHUNK);
                put(out, doc.meter, [b' '; BYTE_CHUNK].get(..len).ok_or(MemError::Overflow)?)?;
                if n > len { self.push(Indent(n - len))?; }
                Ok(())
            }
            Units(id, at, i) => self.units(id, at, i, doc, out),
            Text(id, pos, escaped) => self.text(id, pos, escaped, doc, out),
            Scalar(Value::Text(id)) => self.text(id, 0, true, doc, out),
            Scalar(Value::Bool(b)) => put(out, doc.meter, if b { b"true" } else { b"false" }),
            Scalar(Value::Num(n)) => number(n, out, doc.meter, &mut self.number),
            Scalar(_) => error(doc, b"Cannot convert object to primitive value"),
        }
    }
}
