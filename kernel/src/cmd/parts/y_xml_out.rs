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
    Err(json::message(doc.values.budget(), &[detail]))
}

enum Task {
    Element(Name, Value, usize, usize),
    Attributes(Fields, usize, usize, bool),
    Children(Fields, usize, usize),
    CheckAttribute(ArrayId, usize, usize),
    Nulls(ArrayId, Name, usize, usize, usize),
    Items(ArrayId, Option<Name>, usize, usize, usize),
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
    root: Option<Value>,
    mark: u64,
}

impl XmlWriter {
    pub(crate) fn new(root: Value, budget: &Budget) -> Self {
        Self { root: Some(root), mark: 0, tasks: KVec::new_in(budget), number: KString::new_in(budget) }
    }

    #[inline(never)]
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
    #[inline(never)]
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
    #[inline(never)]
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

    #[inline(never)]
    fn emit(&mut self, task: Task, doc: &mut Doc<'_>, out: &mut KChunks) -> Result {
        use Task::*;
        match task {
            Element(name, value, level, depth) => self.element(name, value, level, depth, doc),
            Attributes(fields, level, depth, pi) => self.fields(fields, level, depth, pi, doc),
            Children(mut fields, level, depth) => {
                if let Some((key, value)) = fields.next(doc) {
                    let inline = fields.content == Some(key);
                    self.push(Children(fields, level, depth))?;
                    if inline { return self.push(Scalar(value)); }
                    self.child(Name::Key(key), value, level, depth, doc)?;
                }
                Ok(())
            }
            // Attribute arrays still undergo primitive conversion before becoming children.
            CheckAttribute(id, i, depth) => {
                if let Some(&value) = doc.values.array(id).get(i) {
                    self.push(CheckAttribute(id, i + 1, depth))?;
                    match value {
                        Value::Array(inner) => {
                            doc.meter.depth(depth as u64 + 1)?;
                            self.push(CheckAttribute(inner, 0, depth + 1))?;
                        }
                        Value::Object(_) => self.push(Scalar(value))?,
                        _ => {}
                    }
                }
                Ok(())
            }
            // Repeated elements group self-closing tags first. Keep both passes resumable.
            Nulls(id, name, i, level, depth) => {
                if let Some(&value) = doc.values.array(id).get(i) {
                    self.push(Nulls(id, name, i + 1, level, depth))?;
                    if value == Value::Null { self.push(Element(name, value, level, depth))?; }
                }
                Ok(())
            }
            Items(id, name, i, level, depth) => {
                if let Some(&value) = doc.values.array(id).get(i) {
                    self.push(Items(id, name, i + 1, level, depth))?;
                    if let Some(key) = name {
                        if value != Value::Null { self.push(Element(key, value, level, depth))?; }
                    } else {
                        self.child(Name::Index(i), value, level, depth, doc)?;
                    }
                }
                Ok(())
            }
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
            Scalar(Value::Null) => put(out, doc.meter, b"null"),
            Scalar(Value::Array(_)) => error(doc, b"t.replace is not a function"),
            Scalar(_) => error(doc, b"Cannot convert object to primitive value"),
        }
    }
}

// Compact child keys in place while draining attributes into the opening tag.
// The second pass visits children in the arena's numeric-then-insertion order.
struct Fields {
    id: ObjectId,
    keys: KVec<TextId>,
    at: usize,
    kept: usize,
    content: Option<TextId>,
    compared: usize,
    attribute: bool,
    inline: bool,
}

enum Field {
    More,
    Attribute(TextId, Value),
    CheckAttribute(ArrayId),
    Done,
}

impl Fields {
    fn new(id: ObjectId, depth: usize, doc: &mut Doc<'_>) -> Result<Self> {
        doc.meter.depth(depth as u64)?;
        let mut keys = KVec::new_in(doc.values.budget());
        doc.meter.charge(doc.values.object_len(id) as u64)?;
        doc.values.keys_in_order(id, &mut keys, doc.meter)?;
        Ok(Self { id, keys, at: 0, kept: 0, content: None, compared: 0, attribute: false, inline: false })
    }

    fn next(&mut self, doc: &Doc<'_>) -> Option<(TextId, Value)> {
        let key = *self.keys.as_slice().get(self.at)?;
        self.at += 1;
        Some((key, doc.values.object_get(self.id, key)?))
    }

    fn scan(&mut self, element: bool, doc: &mut Doc<'_>) -> Result<Field> {
        let Some(&key) = self.keys.as_slice().get(self.at) else {
            self.keys.truncate(self.kept);
            self.at = 0;
            return Ok(Field::Done);
        };
        let bytes = doc.values.text(key);
        let prefix = doc.options.xml_attribute_prefix;
        let label = doc.options.xml_content_name;
        let start = self.compared;
        if start == 0 {
            self.attribute = bytes.len() > prefix.len();
            self.inline = bytes.len() == label.len();
        }
        let end = start.saturating_add(BYTE_CHUNK).min(bytes.len());
        doc.meter.charge((end - start) as u64)?;
        if self.attribute && start < prefix.len() {
            let range = start..end.min(prefix.len());
            self.attribute = bytes.get(range.clone()) == prefix.get(range);
        }
        if self.inline {
            self.inline = bytes.get(start..end) == label.get(start..end);
        }
        if (self.attribute && end < prefix.len()) || (self.inline && end < label.len()) {
            self.compared = end;
            return Ok(Field::More);
        }
        self.compared = 0;
        self.at += 1;
        let value = doc.values.object_get(self.id, key).ok_or(MemError::Overflow)?;
        match value {
            Value::Array(id) if doc.values.array(id).is_empty() => return Ok(Field::More),
            // A sole content key inside an element is coerced to text. Count original
            // keys here, including attributes and empty arrays removed by this pass.
            _ if self.inline => {
                if (element && self.keys.len() == 1) || matches!(value, Value::Text(_) | Value::Bool(_) | Value::Num(_)) {
                    self.content = Some(key);
                }
            }
            Value::Array(_) => {}
            Value::Object(_) if !element => {}
            Value::Null if self.attribute => return Ok(Field::More),
            _ if self.attribute => return Ok(Field::Attribute(key, value)),
            _ => {}
        }
        *self.keys.as_mut_slice().get_mut(self.kept).ok_or(MemError::Overflow)? = key;
        self.kept += 1;
        if element && self.attribute && !self.inline {
            if let Value::Array(id) = value { return Ok(Field::CheckAttribute(id)); }
        }
        Ok(Field::More)
    }
}

impl XmlWriter {
    // Tasks execute last-in first-out. Boolean true is a bare attribute.
    fn attribute(&mut self, key: TextId, value: Value, prefix: usize) -> Result {
        use Task::*;
        if value != Value::Bool(true) {
            self.push(Bytes(b"\""))?;
            self.push(Scalar(value))?;
            self.push(Bytes(b"=\""))?;
        }
        self.push(Text(key, prefix, false))?;
        self.push(Bytes(b" "))
    }

    fn indent(&mut self, level: usize, doc: &Doc<'_>) -> Result {
        if level != 0 && !doc.options.flags.compact {
            self.push(Task::Indent(level.saturating_mul(doc.options.indent as usize)))?;
        }
        Ok(())
    }
}

impl XmlWriter {
    #[inline(never)]
    fn child(&mut self, name: Name, value: Value, level: usize, depth: usize, doc: &Doc<'_>) -> Result {
        if let Value::Array(id) = value {
            doc.meter.depth(depth as u64 + 1)?;
            self.push(Task::Items(id, Some(name), 0, level, depth + 1))?;
            self.push(Task::Nulls(id, name, 0, level, depth + 1))
        } else {
            self.push(Task::Element(name, value, level, depth))
        }
    }

    #[inline(never)]
    fn element(&mut self, name: Name, value: Value, level: usize, depth: usize, doc: &mut Doc<'_>) -> Result {
        use Task::*;
        let pi = matches!(name, Name::Key(key) if doc.values.text(key).first() == Some(&b'?'));
        if !doc.options.flags.compact { self.push(Bytes(b"\n"))?; }
        if !pi && value != Value::Null {
            self.push(Bytes(b">"))?;
            self.name(name)?;
            self.push(Bytes(b"</"))?;
        }
        match value {
            Value::Object(id) => {
                let fields = Fields::new(id, depth + 1, doc)?;
                self.push(Attributes(fields, level + 1, depth + 1, pi))?;
            }
            _ if pi => self.push(Bytes(b"?>"))?,
            Value::Null => self.push(Bytes(b"/>"))?,
            Value::Array(id) => {
                doc.meter.depth(depth as u64 + 1)?;
                if !doc.values.array(id).is_empty() {
                    self.indent(level, doc)?;
                    self.push(Items(id, None, 0, level + 1, depth + 1))?;
                }
                self.push(Bytes(if doc.options.flags.compact || doc.values.array(id).is_empty() { b">" } else { b">\n" }))?;
            }
            _ => {
                self.push(Scalar(value))?;
                self.push(Bytes(b">"))?;
            }
        }
        self.name(name)?;
        self.push(Bytes(b"<"))?;
        self.indent(level, doc)
    }

    #[inline(never)]
    fn fields(&mut self, mut fields: Fields, level: usize, depth: usize, pi: bool, doc: &mut Doc<'_>) -> Result {
        use Task::*;
        match fields.scan(level != 0, doc)? {
            Field::More => self.push(Attributes(fields, level, depth, pi)),
            Field::CheckAttribute(id) => {
                doc.meter.depth(depth as u64 + 1)?;
                self.push(Attributes(fields, level, depth, pi))?;
                self.push(CheckAttribute(id, 0, depth + 1))
            }
            Field::Attribute(key, value) => {
                self.push(Attributes(fields, level, depth, pi))?;
                if level == 0 { return Ok(()); }
                self.attribute(key, value, doc.options.xml_attribute_prefix.len())
            }
            Field::Done if pi => self.push(Bytes(b"?>")),
            Field::Done => {
                let block = fields.kept > usize::from(fields.content.is_some());
                if block { self.indent(level.saturating_sub(1), doc)?; }
                if fields.kept != 0 { self.push(Children(fields, level, depth))?; }
                if level != 0 {
                    self.push(Bytes(if block && !doc.options.flags.compact { b">\n" } else { b">" }))?;
                }
                Ok(())
            }
        }
    }

    /// Retain the staged output across polls. True means the complete record is ready.
    #[inline(never)]
    pub(crate) fn poll(&mut self, doc: &mut Doc<'_>, out: &mut KChunks,
        mut should_yield: impl FnMut() -> bool) -> Result<bool> {
        use Task::*;
        for _ in 0..32 {
            if should_yield() { break; }
            doc.meter.charge(1)?;
            if let Some(root) = self.root.take() {
                self.mark = out.len();
                match root {
                    Value::Array(id) => {
                        doc.meter.depth(1)?;
                        self.push(Items(id, None, 0, 0, 1))?;
                    }
                    Value::Object(id) => self.push(Attributes(Fields::new(id, 1, doc)?, 0, 1, false))?,
                    Value::Text(id) => self.push(Units(id, 0, 0))?,
                    Value::Null => return error(doc, b"Cannot read properties of null (reading '?xml')").map(|_| true),
                    _ => {}
                }
            } else if let Some(task) = self.tasks.pop() {
                self.emit(task, doc, out)?;
            } else {
                if out.len() > self.mark && !doc.options.flags.join { put(out, doc.meter, b"\n")?; }
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// L15b-1 Write entry. Cooperative callers retain XmlWriter and supply their fuel callback.
pub(crate) fn write(root: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result {
    let mut writer = XmlWriter::new(root, doc.values.budget());
    while !writer.poll(doc, out, || false)? {}
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::y_format::{Csv, Scan, Scanner, Write};
    use crate::cmd::jq_core::{Caps, JsonMode, Meter, Next, Reader, Values};
    use crate::fiber::Fail;
    use crate::limits::Resolved;
    use crate::mem::LimitId;

    type Test<T = ()> = core::result::Result<T, &'static str>;

    fn setup(check: impl FnOnce(&mut Doc<'_>, Caps) -> Test) -> Test {
        crate::mem::testing::reset(1 << 30);
        let b = Budget::root(LimitId(40), 1 << 40).map_err(|_| "budget")?;
        let limits = Resolved::of_profile(0);
        let caps = Caps::of_limits(&limits);
        let mut meter = Meter::new(caps, &b);
        let Ok(Scan::Ready(options)) = Scanner::default().poll(&[], &mut meter, || false)
            else { return Err("options") };
        check(&mut Doc { values: &mut Values::new_in(&b), meter: &mut meter,
            options: &options, csv: &mut Csv::new(&limits) }, caps)
    }

    fn decode(input: &[u8], doc: &mut Doc<'_>) -> Test<Value> {
        let mut reader = Reader::new(input, JsonMode::Single, doc.values.budget()).map_err(|_| "json")?;
        let Ok(Next::Item(root)) = reader.next(doc.values, doc.meter) else { return Err("root") };
        Ok(root)
    }

    fn field(obj: Value, key: &[u8], values: &mut Values) -> Test<Value> {
        let Value::Object(id) = obj else { return Err("object") };
        let key = values.try_text(key, key.len() as u32).map_err(|_| "key")?;
        values.object_get(id, key).ok_or("field")
    }

    fn steps(input: &[u8], doc: &mut Doc<'_>) -> Test<Vec<Value>> {
        let Value::Array(id) = field(decode(input, doc)?, b"steps", doc.values)? else { return Err("steps") };
        Ok(doc.values.array(id).to_vec())
    }

    fn text(row: Value, key: &[u8], values: &mut Values) -> Test<TextId> {
        let Value::Text(id) = field(row, key, values)? else { return Err("step text") };
        Ok(id)
    }

    fn replay(case: &[u8], snap: &[u8]) -> Test {
        setup(|doc, _| {
            let inputs = steps(case, doc)?;
            let expected = steps(snap, doc)?;
            if inputs.is_empty() || inputs.len() != expected.len() { return Err("probe count"); }
            let encode: Write = write;
            for (step, result) in inputs.into_iter().zip(expected) {
                let input = text(step, b"stdin", doc.values)?;
                let output = text(result, b"stdout", doc.values)?;
                let stderr = text(result, b"stderr", doc.values)?;
                let script = text(step, b"script", doc.values)?;
                // These fixtures use space-separated, unquoted arguments.
                let words = doc.values.text(script).strip_prefix(b"yq ").ok_or("command")?;
                let args = words.split(|&b| b == b' ').map(|w| {
                    crate::util::bytes_in(w, doc.values.budget()).map_err(|_| "argument")
                }).collect::<Test<Vec<_>>>()?;
                let Ok(Scan::Ready(options)) = Scanner::default().poll(&args, doc.meter, || false)
                    else { return Err("options") };
                let root = decode(&doc.values.text(input).to_vec(), doc)?;
                let mut out = KChunks::new_in(doc.values.budget());
                let mut record = Doc { options: &options, values: doc.values, meter: doc.meter, csv: doc.csv };
                let written = encode(root, &mut record, &mut out);
                let err = doc.values.text(stderr);
                match written {
                    Ok(()) if err.is_empty() && out.chunks().flatten().eq(doc.values.text(output)) => {}
                    Err(QueryFail::Parse(detail)) if err.strip_prefix(b"yq: parse error: ")
                        .and_then(|s| s.strip_suffix(b"\n")) == Some(detail.as_slice()) => {}
                    _ => return Err("XML replay"),
                }
            }
            Ok(())
        })
    }

    #[test]
    fn recorded_xml_output() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b2-s2/03-xml-out.case.json"),
            include_bytes!("../../../../test/cases/l15b2-s2/03-xml-out.snap.json"))
    }

    #[test]
    fn recorded_mixed_content() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b2-s2/90-mixed-content.case.json"),
            include_bytes!("../../../../test/cases/l15b2-s2/90-mixed-content.snap.json"))
    }

    #[test]
    fn limits_at_and_beyond() -> Test {
        setup(|doc, caps| {
            let root = decode(br#"{"r":{"a":[1]}}"#, doc)?;
            let len = b"<r>\n  <a>1</a>\n</r>\n\n".len() as u64;
            let exact = Caps { depth: 3, output: len, string: len, ..caps };
            for (cap, name) in [(exact, ""), (Caps { depth: 2, ..exact }, "maxQueryDepth"),
                (Caps { output: len - 1, ..exact }, "maxOutputSize"),
                (Caps { string: len - 1, ..exact }, "maxStringLength"),
                (Caps { work: 0, ..exact }, "maxWorkUnits")] {
                *doc.meter = Meter::new(cap, doc.values.budget());
                let mut out = KChunks::new_in(doc.values.budget());
                match write(root, doc, &mut out) {
                    Ok(()) if name.is_empty() && out.len() == len => {}
                    Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) if limit == name && out.len() < len => {}
                    _ => return Err("limit"),
                }
            }
            Ok(())
        })
    }

    #[test]
    fn resume_attributes_and_text() -> Test {
        setup(|doc, _| {
            let pad = "é".repeat(BYTE_CHUNK * 4);
            let input = [r#"{"r":{"+content":"<>'","z":[null,{}],"+@id":""#, &pad, r#"&\""}}"#].concat();
            let expected = ["<r id=\"", &pad, "&amp;&quot;\">\n&lt;&gt;&apos;  <z/>\n  <z></z>\n</r>\n\n"].concat();
            let root = decode(input.as_bytes(), doc)?;
            let mut writer = XmlWriter::new(root, doc.values.budget());
            let mut out = KChunks::new_in(doc.values.budget());
            for _ in 0..128 {
                let before = out.len();
                if !matches!(writer.poll(doc, &mut out, || true), Ok(false)) || before != out.len() {
                    return Err("zero fuel");
                }
                let mut used = false;
                let done = writer.poll(doc, &mut out, || core::mem::replace(&mut used, true)).map_err(|_| "poll")?;
                if done && out.chunks().flatten().eq(expected.as_bytes()) { return Ok(()); }
                if done { return Err("resumed output"); }
            }
            Err("no progress")
        })
    }
}
