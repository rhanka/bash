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
    #[inline(never)]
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
    #[inline(never)]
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

fn null_error(doc: &mut Doc<'_>, table: bool) -> Result<(), QueryFail> {
    let detail: &[u8] = if table {
        b"Cannot read properties of null (reading 'getUTCDate')"
    } else {
        b"arrays cannot contain null or undefined values"
    };
    doc.meter.charge(detail.len() as u64)?;
    doc.meter.string(detail.len() as u64)?;
    Err(json::message(doc.values.budget(), &[detail]))
}

impl TomlWriter {
    fn enter(&mut self, doc: &Doc<'_>) -> Result<(), QueryFail> {
        doc.meter.depth(self.depth + 1)?;
        self.depth += 1;
        Ok(())
    }

    // Reserve one member per tick before asking the arena for its numeric-key ordering.
    #[inline(never)]
    fn open(&mut self, id: ObjectId, kind: Kind, at: usize, doc: &mut Doc<'_>) -> Result<(), QueryFail> {
        if at == 0 { self.enter(doc)?; }
        if at < doc.values.object_len(id) {
            doc.meter.member(false, at)?;
            self.tasks.try_push(Task::Open(id, kind, at + 1))?;
        } else {
            let mut keys = KVec::new_in(doc.values.budget());
            doc.values.keys_in_order(id, &mut keys, doc.meter)?;
            let table = Table { id, kind, keys, next: 0, deferred: 0, rows: false };
            self.tasks.try_push(Task::Rows(table, 0))?;
        }
        Ok(())
    }

    fn header(&mut self, double: bool, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
        if self.blank { put(out, doc.meter, b"\n")?; }
        put(out, doc.meter, if double { b"[[" } else { b"[" })?;
        self.tasks.try_push(Task::Header(0, double))?;
        Ok(())
    }

    fn end_rows(&mut self, mut t: Table, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
        if t.kind == Kind::Inline {
            self.depth -= 1;
            return put(out, doc.meter, if t.rows { b" }" } else { b"}" });
        }
        let empty = t.deferred == 0;
        let kind = t.kind;
        let rows = t.rows;
        t.next = 0;
        self.tasks.try_push(Task::Children(t))?;
        // A path-only parent is implicit. Empty tables and array elements need a header.
        if !rows && (empty || kind == Kind::Element) {
            if kind == Kind::Root {
                put(out, doc.meter, b"\n")?;
            } else {
                self.header(kind == Kind::Element, doc, out)?;
                self.blank = empty && kind == Kind::Element;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn rows(&mut self, mut t: Table, scan: usize, doc: &mut Doc<'_>, out: &mut KChunks)
        -> Result<(), QueryFail> {
        let Some(&key) = t.keys.get(t.next) else { return self.end_rows(t, doc, out) };
        let value = doc.values.object_get(t.id, key).unwrap_or(Value::Null);
        let inline = t.kind == Kind::Inline;
        let section = match value {
            Value::Null if inline => return null_error(doc, true),
            Value::Object(_) => !inline,
            Value::Array(id) if !inline => {
                doc.meter.depth(self.depth + 1)?;
                match doc.values.array(id).get(scan) {
                    Some(Value::Object(_)) => {
                        self.tasks.try_push(Task::Rows(t, scan + 1))?;
                        return Ok(());
                    }
                    Some(Value::Null) => return null_error(doc, true),
                    None => scan != 0,
                    _ => false,
                }
            }
            _ => false,
        };
        t.next += 1;
        if section {
            if let Some(slot) = t.keys.get_mut(t.deferred) { *slot = key; }
            t.deferred += 1;
        }
        if section || matches!(value, Value::Missing | Value::Null) {
            self.tasks.try_push(Task::Rows(t, 0))?;
            return Ok(());
        }

        let first = !t.rows;
        let kind = t.kind;
        t.rows = true;
        self.tasks.try_push(Task::Rows(t, 0))?;
        if !inline { self.tasks.try_push(Task::Bytes(b"\n"))?; }
        self.tasks.try_push(Task::Value(value))?;
        self.tasks.try_push(Task::Bytes(b" = "))?;
        self.tasks.try_push(Task::Key(key, 0))?;
        if inline {
            put(out, doc.meter, if first { b" " } else { b", " })?;
        } else {
            if first && kind != Kind::Root { self.header(kind == Kind::Element, doc, out)?; }
            self.blank = true;
        }
        Ok(())
    }
}

impl TomlWriter {
    #[inline(never)]
    fn children(&mut self, mut t: Table, doc: &mut Doc<'_>) -> Result<(), QueryFail> {
        if t.next == t.deferred {
            self.depth -= 1;
            return Ok(());
        }
        let Some(&key) = t.keys.get(t.next) else { return Ok(()) };
        let child = doc.values.object_get(t.id, key);
        t.next += 1;
        self.tasks.try_push(Task::Children(t))?;
        self.path.try_push(key)?;
        self.tasks.try_push(Task::PopPath)?;
        match child {
            Some(Value::Object(id)) => self.tasks.try_push(Task::Open(id, Kind::Section, 0))?,
            Some(Value::Array(id)) => {
                self.enter(doc)?;
                self.tasks.try_push(Task::Tables(id, 0))?;
            }
            _ => {}
        }
        Ok(())
    }

    fn array(&mut self, id: ArrayId, at: usize, tables: bool, doc: &mut Doc<'_>, out: &mut KChunks)
        -> Result<(), QueryFail> {
        if let Some(&item) = doc.values.array(id).get(at) {
            doc.meter.member(true, at)?;
            if let (true, Value::Object(child)) = (tables, item) {
                self.tasks.try_push(Task::Tables(id, at + 1))?;
                self.tasks.try_push(Task::Open(child, Kind::Element, 0))?;
            } else {
                put(out, doc.meter, if at == 0 { b" " } else { b", " })?;
                self.tasks.try_push(Task::Array(id, at + 1))?;
                self.tasks.try_push(Task::Value(item))?;
            }
        } else {
            self.depth -= 1;
            if !tables { put(out, doc.meter, if at == 0 { b"]" } else { b" ]" })?; }
        }
        Ok(())
    }

    #[inline(never)]
    fn value(&mut self, value: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
        match value {
            Value::Missing | Value::Null => return null_error(doc, false),
            Value::Text(id) => self.quote(id, doc, out)?,
            Value::Num(n) => number(n, out, doc.meter, &mut self.number)?,
            Value::Bool(b) => put(out, doc.meter, if b { b"true" } else { b"false" })?,
            Value::Array(id) => {
                self.enter(doc)?;
                put(out, doc.meter, b"[")?;
                self.tasks.try_push(Task::Array(id, 0))?;
            }
            Value::Object(id) => {
                put(out, doc.meter, b"{")?;
                self.tasks.try_push(Task::Open(id, Kind::Inline, 0))?;
            }
        }
        Ok(())
    }

    /// Resume with the same arena and staged sink. A cancelled invocation drops both.
    #[inline(never)]
    pub(crate) fn poll(&mut self, root: Value, doc: &mut Doc<'_>, out: &mut KChunks,
        mut should_yield: impl FnMut() -> bool) -> Result<bool, QueryFail> {
        while !should_yield() {
            doc.meter.charge(1)?;
            if !self.started {
                self.started = true;
                let Value::Object(id) = root else { return Ok(true) };
                self.tasks.try_push(Task::Finish)?;
                self.tasks.try_push(Task::Open(id, Kind::Root, 0))?;
            }
            let Some(task) = self.tasks.pop() else { return Ok(true) };
            match task {
                Task::Open(id, kind, at) => self.open(id, kind, at, doc)?,
                Task::Rows(t, scan) => self.rows(t, scan, doc, out)?,
                Task::Children(t) => self.children(t, doc)?,
                Task::Tables(id, at) => self.array(id, at, true, doc, out)?,
                Task::PopPath => { self.path.pop(); }
                Task::Header(at, double) => {
                    if let Some(&id) = self.path.get(at) {
                        if at != 0 { put(out, doc.meter, b".")?; }
                        self.tasks.try_push(Task::Header(at + 1, double))?;
                        self.tasks.try_push(Task::Key(id, 0))?;
                    } else {
                        put(out, doc.meter, if double { b"]]\n" } else { b"]\n" })?;
                    }
                }
                Task::Key(id, at) => self.key(id, at, doc, out)?,
                Task::Text(id, at, quoted) => self.text(id, at, quoted, doc, out)?,
                Task::Value(value) => self.value(value, doc, out)?,
                Task::Array(id, at) => self.array(id, at, false, doc, out)?,
                Task::Bytes(bytes) => put(out, doc.meter, bytes)?,
                Task::Finish => {
                    if !doc.options.flags.join { put(out, doc.meter, b"\n")?; }
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

/// Y1 adapter for a single result. A command frame can poll TomlWriter directly.
pub(crate) fn write(root: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
    let mut writer = TomlWriter::new(doc.values.budget());
    writer.poll(root, doc, out, || false)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::jq_core::{Caps, JsonMode, Meter, Next, Reader, Values};
    use crate::cmd::parts::y_format::{Csv, Format, Scan, Scanner, Write};
    use crate::fiber::Fail;
    use crate::limits::Resolved;
    use crate::mem::LimitId;

    type Test<T = ()> = Result<T, &'static str>;

    fn budget() -> Test<Budget> {
        crate::mem::testing::reset(1 << 30);
        Budget::root(LimitId(40), 1 << 40).map_err(|_| "budget")
    }

    fn parse(src: &[u8], values: &mut Values) -> Test<Value> {
        let mut m = Meter::new(Caps::of_limits(&Resolved::of_profile(3)), values.budget());
        let mut reader = Reader::new(src, JsonMode::Single, values.budget()).map_err(|_| "reader")?;
        let Ok(Next::Item(root)) = reader.next(values, &mut m) else { return Err("JSON input") };
        Ok(root)
    }

    fn field(values: &mut Values, object: Value, key: &[u8]) -> Test<Value> {
        let Value::Object(id) = object else { return Err("object") };
        let name = values.try_text(key, key.len() as u32).map_err(|_| "key")?;
        values.object_get(id, name).ok_or("field")
    }

    fn steps(src: &[u8], values: &mut Values) -> Test<Vec<Value>> {
        let root = parse(src, values)?;
        let Value::Array(id) = field(values, root, b"steps")? else { return Err("steps") };
        Ok(values.array(id).to_vec())
    }

    fn render(src: &[u8], limits: &[(&str, u64)], tiny: bool) -> Test<Vec<u8>> {
        run(src, limits, tiny, false)
    }

    fn run(src: &[u8], limits: &[(&str, u64)], tiny: bool, join: bool) -> Test<Vec<u8>> {
        let b = budget()?;
        let mut values = Values::new_in(&b);
        let root = parse(src, &mut values)?;
        let mut lim = Resolved::of_profile(0);
        let mut m = Meter::new(Caps::of_limits(&lim), &b);
        let Ok(Scan::Ready(mut options)) = Scanner::default().poll(&[], &mut m, || false)
            else { return Err("options") };
        options.input = Format::Json;
        options.output = Format::Toml;
        options.flags.join = join;
        for &(name, cap) in limits {
            if !lim.set(name, cap) { return Err("unknown limit"); }
        }
        let mut csv = Csv::new(&lim);
        m = Meter::new(Caps::of_limits(&lim), &b);
        let mut doc = Doc { values: &mut values, meter: &mut m, options: &options, csv: &mut csv };
        let mut out = KChunks::new_in(&b);
        if !tiny {
            let adapter: Write = write;
            adapter(root, &mut doc, &mut out).map_err(|_| "write")?;
            return Ok(out.chunks().flatten().copied().collect());
        }
        let mut writer = TomlWriter::new(&b);
        if !matches!(writer.poll(root, &mut doc, &mut out, || true), Ok(false)) || !out.is_empty() {
            return Err("zero fuel");
        }
        for _ in 0..src.len() * 20 + 20 {
            let mut spent = false;
            match writer.poll(root, &mut doc, &mut out, || core::mem::replace(&mut spent, true)) {
                Ok(false) => continue,
                Ok(true) => return Ok(out.chunks().flatten().copied().collect()),
                Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) => return Err(limit),
                Err(QueryFail::Parse(detail)) => return Err(match detail.as_slice() {
                    b"arrays cannot contain null or undefined values" => "null item",
                    b"Cannot read properties of null (reading 'getUTCDate')" => "null table",
                    _ => "other error",
                }),
                Err(_) => return Err("unexpected failure"),
            }
        }
        Err("stalled writer")
    }

    #[test]
    fn pinned_toml_output() -> Test {
        let b = budget()?;
        let mut v = Values::new_in(&b);
        let inputs = steps(include_bytes!("../../../../test/cases/l15b2-s5/06-toml-out.case.json"), &mut v)?;
        let expected = steps(include_bytes!("../../../../test/cases/l15b2-s5/06-toml-out.snap.json"), &mut v)?;
        if inputs.len() != 5 || expected.len() != 5 { return Err("probe count"); }
        for (input, snap) in inputs.into_iter().zip(expected) {
            let Value::Text(src) = field(&mut v, input, b"stdin")? else { return Err("stdin") };
            let Value::Text(want) = field(&mut v, snap, b"stdout")? else { return Err("stdout") };
            for tiny in [false, true] {
                if render(v.text(src), &[], tiny)? != v.text(want) { return Err("TOML bytes"); }
            }
        }
        Ok(())
    }

    #[test]
    fn dotted_paths_and_table_arrays() -> Test {
        let src = br#"{"a.b":{"d e":{"":4}},"z-1":3,"o\"k":4,"3":false,"2":true}"#;
        if render(src, &[], true)? != b"2 = true\n3 = false\nz-1 = 3\n\"o\\\"k\" = 4\n\n[\"a.b\".\"d e\"]\n\"\" = 4\n\n" {
            return Err("key order or quoting");
        }
        let src = br#"{"a":[{"p":1,"x":{"k":2}},{"p":2}],"z":1}"#;
        if render(src, &[], true)? != b"z = 1\n\n[[a]]\np = 1\n\n[a.x]\nk = 2\n\n[[a]]\np = 2\n\n" {
            return Err("array path");
        }
        for (src, want) in [
            (br#"{"root":{"x":"3"}}"#.as_slice(), b"[root]\nx = \"3\"\n\n".as_slice()),
            (br#"{"a":{"b":[{"c":2}]}}"#, b"[[a.b]]\nc = 2\n\n"),
            (br#"{"a":{},"b":{"r":3}}"#, b"[a]\n[b]\nr = 3\n\n"),
            (br#"{"a":[{},{}]}"#, b"[[a]]\n\n[[a]]\n\n"),
            (br#"{"n":null}"#, b"\n\n"),
            (br#"{"v":[1,{"a":2},[false,[]]]}"#, b"v = [ 1, { a = 2 }, [ false, [] ] ]\n\n"),
        ] {
            if render(src, &[], true)? != want { return Err("table layout"); }
        }
        Ok(())
    }

    #[test]
    fn joined_records_keep_the_table_terminator() -> Test {
        if run(br#"{"a":1}"#, &[], true, true)? != b"a = 1\n" { return Err("joined table"); }
        if run(b"{}", &[], false, true)? != b"\n" { return Err("empty table"); }
        if !run(b"[]", &[], true, true)?.is_empty() { return Err("non-map"); }
        Ok(())
    }

    #[test]
    fn deep_paths_stop_before_output() -> Test {
        let deep = [r#"{"a":"#.repeat(512), "1".into(), "}".repeat(512)].concat();
        let expected = ["[", &"a.".repeat(510), "a]\na = 1\n\n"].concat();
        if render(deep.as_bytes(), &[("maxQueryDepth", 512)], true)? != expected.as_bytes() {
            return Err("deep section header");
        }
        if render(deep.as_bytes(), &[("maxQueryDepth", 511)], true) != Err("maxQueryDepth") {
            return Err("nested section depth");
        }
        Ok(())
    }

    #[test]
    fn text_and_key_chunk_boundaries() -> Test {
        let key = "k".repeat(BYTE_CHUNK * 3);
        let text = "é".repeat(BYTE_CHUNK);
        let src = ["{\"", &key, " \":\"", &text, "\\u000b\\u007f\\t\\n\\r\\b\\f\\\"\\\\\"}"].concat();
        let want = ["\"", &key, " \" = \"", &text, "\\u000b\\u007f\\t\\n\\r\\b\\f\\\"\\\\\"\n\n"].concat();
        if render(src.as_bytes(), &[], true)? != want.as_bytes() { return Err("basic string"); }
        Ok(())
    }

    #[test]
    fn exact_caps_and_one_over() -> Test {
        let doc = br#"{"a":[{"b":1}]}"#;
        let expected = b"[[a]]\nb = 1\n\n";
        for (name, cap) in [
            ("maxQueryDepth", 3), ("maxQueryElements", 3), ("maxArrayElements", 1),
            ("maxStringLength", expected.len() as u64), ("maxOutputSize", expected.len() as u64),
        ] {
            if render(doc, &[(name, cap)], true)? != expected { return Err("exact cap"); }
            if render(doc, &[(name, cap - 1)], true) != Err(name) { return Err(name); }
        }
        if render(doc, &[("maxWorkUnits", 0)], true) != Err("maxWorkUnits") { return Err("work"); }
        if render(br#"{"a":[1,null]}"#, &[], true) != Err("null item") { return Err("null item"); }
        if render(br#"{"a":[null]}"#, &[], true) != Err("null table") { return Err("null table"); }
        Ok(())
    }

    #[test]
    fn cancellation_releases_the_stack_and_staged_bytes() -> Test {
        let b = budget()?;
        let mut values = Values::new_in(&b);
        let root = parse(br#"{"a":[{"x":12,"nested":{"z":0}}]}"#, &mut values)?;
        let lim = Resolved::of_profile(0);
        let mut csv = Csv::new(&lim);
        let mut meter = Meter::new(Caps::of_limits(&lim), &b);
        let Ok(Scan::Ready(options)) = Scanner::default().poll(&[], &mut meter, || false)
            else { return Err("options") };
        let mut doc = Doc { options: &options, values: &mut values, meter: &mut meter, csv: &mut csv };
        let before = b.used();
        {
            let mut out = KChunks::new_in(&b);
            let mut writer = TomlWriter::new(&b);
            let mut ticks = 0;
            let result = writer.poll(root, &mut doc, &mut out, || { ticks += 1; ticks > 16 });
            if !matches!(result, Ok(false)) || out.is_empty() { return Err("mid-write suspension"); }
        }
        if b.used() != before { return Err("retained allocation"); }
        Ok(())
    }
}
