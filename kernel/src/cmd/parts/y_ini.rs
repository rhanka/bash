//! INI for yq (L15b-3 §5.1). Offsets and arena IDs survive a yield.
use super::y_format::Doc;
use crate::cmd::jq_core::{emit, Meter, Next, ObjectId, QueryFail, Style, TextId, Value, Writer};
use crate::fiber::BYTE_CHUNK;
use crate::mem::{KBytes, KChunks, KVec, MemError};

type Result<T> = core::result::Result<T, QueryFail>;

#[derive(Default, Clone, Copy)]
struct Span {
    at: usize,
    end: usize,
}

impl Span {
    fn bytes<'a>(&self, input: &'a [u8]) -> &'a [u8] {
        input.get(self.at..self.end).unwrap_or_default()
    }
}

#[derive(Default)]
struct Row {
    key: Span,
    value: Option<Span>,
    quote: Option<u8>,
    escaped: bool,
    comment: bool,
}

impl Row {
    // Retain only significant bounds, even across long runs of spaces.
    fn scan(&mut self, at: usize, b: u8) {
        if self.comment { return; }
        let key = self.value.is_none();
        let field = self.value.as_mut().unwrap_or(&mut self.key);
        let first = field.end == 0;
        if self.escaped {
            self.escaped = false;
        } else if b == b'\\' {
            self.escaped = true;
        } else if let Some(q) = self.quote {
            if b == q { self.quote = None; }
        } else if first && matches!(b, b'"' | b'\'') {
            self.quote = Some(b);
        } else if matches!(b, b';' | b'#') {
            self.comment = true;
            return;
        } else if b == b'=' && key {
            self.value = Some(Span::default());
            return;
        } else if b.is_ascii_whitespace() {
            return;
        }
        if first { field.at = at; }
        field.end = at + 1;
    }
}

fn unicode(tail: &[u8]) -> Option<(char, usize)> {
    let unit = |bytes: &[u8]| {
        let digits = core::str::from_utf8(bytes.strip_prefix(b"\\u")?.get(..4)?).ok()?;
        u16::from_str_radix(digits, 16).ok()
    };
    let hi = unit(tail)?;
    let lo = tail.get(6..).and_then(unit).filter(|n| (0xdc00..=0xdfff).contains(n));
    let pair = (0xd800..=0xdbff).contains(&hi) && lo.is_some();
    let ch = char::decode_utf16(core::iter::once(hi).chain(lo)).next()?.unwrap_or(char::REPLACEMENT_CHARACTER);
    Some((ch, if pair { 12 } else { 6 }))
}

fn character(tail: &[u8], quoted: bool, section: bool) -> (char, usize) {
    if let [b'\\', b, ..] = tail {
        match b {
            b';' | b'#' | b'\\' => return (char::from(*b), 2),
            b'.' if section => return ('.', 2),
            b'u' if quoted => if let Some(decoded) = unicode(tail) { return decoded; },
            _ if quoted => {
                let c = match b {
                    b'n' => '\n', b'r' => '\r', b't' => '\t', b'b' => '\x08', b'f' => '\x0c',
                    b'"' | b'\'' | b'/' => char::from(*b),
                    _ => return ('\\', 1),
                };
                return (c, 2);
            }
            _ => {}
        }
    }
    let head = tail.get(..4).unwrap_or(tail);
    let c = head.utf8_chunks().next().and_then(|s| s.valid().chars().next());
    c.map_or((char::REPLACEMENT_CHARACTER, 1), |c| (c, c.len_utf8()))
}

#[derive(Default)]
struct Field {
    span: Span,
    quoted: bool,
    units: u64,
}

impl Field {
    fn new(mut span: Span, input: &[u8]) -> Self {
        let bytes = span.bytes(input);
        let quoted = bytes.len() >= 2 && matches!(bytes.first(), Some(b'"' | b'\''))
            && bytes.first() == bytes.last();
        if quoted { span.at += 1; span.end -= 1; }
        Self { span, quoted, units: 0 }
    }

    // A dot ends a section component. Each completed component is interned
    // separately so neither huge paths nor payloads need a line-sized copy.
    fn step(&mut self, input: &[u8], section: bool, buf: &mut KBytes, meter: &mut Meter)
        -> Result<Option<bool>> {
        meter.charge(BYTE_CHUNK as u64)?;
        let start = self.span.at;
        while self.span.at - start < BYTE_CHUNK {
            let tail = self.span.bytes(input);
            if tail.is_empty() { return Ok(Some(true)); }
            if section && tail.starts_with(b".") {
                self.span.at += 1;
                return Ok(Some(false));
            }
            let (ch, width) = character(tail, self.quoted, section);
            self.units += ch.len_utf16() as u64;
            meter.string(self.units)?;
            buf.try_extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes())?;
            self.span.at += width;
        }
        Ok(None)
    }

    fn intern(&self, buf: &[u8], doc: &mut Doc<'_>) -> Result<TextId> {
        doc.meter.charge(2 * buf.len() as u64)?;
        let units = u32::try_from(self.units).map_err(|_| MemError::Overflow)?;
        Ok(doc.values.try_text(buf, units)?)
    }
}

#[derive(Clone, Copy)]
enum Part {
    Section,
    Key(bool),
    Value(TextId, bool),
}

pub(crate) struct IniReader {
    at: usize,
    row: Row,
    root: Option<ObjectId>,
    group: Option<ObjectId>,
    depth: u64,
    pending: Option<Part>,
    field: Field,
    buf: KBytes,
}

impl IniReader {
    pub(crate) fn new(doc: &Doc<'_>) -> Self {
        Self {
            at: 0, row: Row::default(), root: None, group: None, depth: 1,
            pending: None, field: Field::default(), buf: KBytes::new_in(doc.values.budget()),
        }
    }

    fn begin(&mut self, input: &[u8], doc: &mut Doc<'_>) -> Result<()> {
        let mut key = self.row.key;
        let bytes = key.bytes(input);
        if bytes.is_empty() { self.row = Row::default(); return Ok(()); }
        if self.root.is_none() {
            doc.meter.depth(1)?;
            self.root = Some(doc.values.try_object()?);
            self.group = self.root;
        }
        self.pending = Some(if self.row.value.is_none() && bytes.starts_with(b"[") && bytes.ends_with(b"]") {
            key.at += 1;
            key.end -= 1;
            self.group = self.root;
            self.depth = 1;
            Part::Section
        } else {
            let array = bytes.ends_with(b"[]");
            if array { key.end -= 2; }
            Part::Key(array)
        });
        self.field = Field::new(key, input);
        Ok(())
    }

    fn assign(&self, doc: &mut Doc<'_>, key: TextId, array: bool, value: Value) -> Result<()> {
        let group = self.group.ok_or(MemError::Overflow)?;
        if array {
            doc.meter.depth(self.depth + 1)?;
            let id = match doc.values.object_get(group, key) {
                Some(Value::Array(id)) => id,
                _ => {
                    doc.meter.member(false, doc.values.object_len(group))?;
                    let id = doc.values.try_array()?;
                    doc.values.try_set(group, key, Value::Array(id))?;
                    id
                }
            };
            doc.meter.member(true, doc.values.array(id).len())?;
            doc.values.try_push(id, value)?;
        } else {
            doc.meter.member(false, doc.values.object_len(group))?;
            doc.values.try_set(group, key, value)?;
        }
        Ok(())
    }

    fn finish(&mut self, part: Part, last: bool, input: &[u8], doc: &mut Doc<'_>) -> Result<()> {
        match part {
            Part::Section => {
                let group = self.group.ok_or(MemError::Overflow)?;
                self.depth += 1;
                doc.meter.depth(self.depth)?;
                let key = self.field.intern(&self.buf, doc)?;
                self.group = Some(match doc.values.object_get(group, key) {
                    Some(Value::Object(id)) => id,
                    _ => {
                        doc.meter.member(false, doc.values.object_len(group))?;
                        let id = doc.values.try_object()?;
                        doc.values.try_set(group, key, Value::Object(id))?;
                        id
                    }
                });
                self.field.units = 0;
                if !last { return Ok(()); }
            }
            Part::Key(array) => {
                let key = self.field.intern(&self.buf, doc)?;
                if let Some(span) = self.row.value {
                    self.field = Field::new(span, input);
                    self.pending = Some(Part::Value(key, array));
                    return Ok(());
                }
                self.assign(doc, key, array, Value::Bool(true))?;
            }
            Part::Value(key, array) => {
                let value = match self.buf.as_slice() {
                    b"true" => Value::Bool(true),
                    b"false" => Value::Bool(false),
                    b"null" => Value::Null,
                    _ => Value::Text(self.field.intern(&self.buf, doc)?),
                };
                self.assign(doc, key, array, value)?;
            }
        }
        self.pending = None;
        self.row = Row::default();
        Ok(())
    }
}

impl IniReader {
    pub(crate) fn poll(&mut self, input: &[u8], doc: &mut Doc<'_>,
        mut should_yield: impl FnMut() -> bool) -> Result<Option<Value>> {
        while !should_yield() {
            if let Some(part) = self.pending {
                let section = matches!(part, Part::Section);
                if let Some(last) = self.field.step(input, section, &mut self.buf, doc.meter)? {
                    self.finish(part, last, input, doc)?;
                    self.buf.clear();
                }
                continue;
            }
            if self.at > input.len() {
                return Ok(Some(self.root.map_or(Value::Null, Value::Object)));
            }
            doc.meter.charge(BYTE_CHUNK as u64)?;
            if self.at == 0 && input.starts_with(b"\xef\xbb\xbf") { self.at = 3; }
            for _ in 0..BYTE_CHUNK {
                let at = self.at;
                self.at += 1;
                match input.get(at) {
                    Some(b'\n' | b'\r') | None => {
                        self.begin(input, doc)?;
                        break;
                    }
                    Some(&b) => self.row.scan(at, b),
                }
            }
        }
        Ok(None)
    }
}

/// Y1 entry point. A command frame can retain IniReader across fuel grants.
pub(crate) fn read(input: &[u8], doc: &mut Doc<'_>) -> Result<Value> {
    let mut reader = IniReader::new(doc);
    loop {
        if let Some(root) = reader.poll(input, doc, || false)? { return Ok(root); }
    }
}

// Defer subsection traversal until after the parent's last scalar. Header
// emission waits for a real pair, so intermediate and empty maps disappear.
struct Group {
    id: ObjectId,
    name: Option<TextId>,
    keys: KVec<TextId>,
    at: usize,
    item: usize,
    children: bool,
    started: bool,
}

#[derive(Clone, Copy)]
enum Payload {
    Inspect(TextId, usize),
    Plain(TextId, usize, bool),
    Json(Value),
}

impl Payload {
    fn step(self, doc: &mut Doc<'_>, out: &mut KChunks, json: &mut Writer) -> Result<Option<Self>> {
        match self {
            Self::Json(v) => match json.poll(v, doc.values, doc.meter, out)? {
                Next::Item(()) => Ok(Some(self)),
                Next::End => Ok(None),
            },
            Self::Inspect(id, at) => {
                let bytes = doc.values.text(id);
                let tail = bytes.get(at..).ok_or(MemError::Overflow)?;
                let piece = tail.get(..BYTE_CHUNK).unwrap_or(tail);
                doc.meter.charge(piece.len() as u64)?;
                let quote = bytes.first().is_some_and(u8::is_ascii_whitespace)
                    || bytes.last().is_some_and(u8::is_ascii_whitespace)
                    || matches!(bytes.first(), Some(b'[' | b'"' | b'\''))
                    || piece.iter().any(|b| matches!(b, b'=' | b'\n' | b'\r'));
                Ok(Some(if quote { Self::Json(Value::Text(id)) }
                    else if piece.len() == tail.len() { Self::Plain(id, 0, false) }
                    else { Self::Inspect(id, at + piece.len()) }))
            }
            Self::Plain(id, at, section) => {
                let tail = doc.values.text(id).get(at..).ok_or(MemError::Overflow)?;
                let piece = tail.get(..BYTE_CHUNK).unwrap_or(tail);
                doc.meter.charge(piece.len() as u64)?;
                let mut start = 0;
                for (i, &b) in piece.iter().enumerate() {
                    if matches!(b, b';' | b'#') || (section && b == b'.') {
                        emit::put(out, doc.meter, piece.get(start..i).ok_or(MemError::Overflow)?)?;
                        emit::put(out, doc.meter, b"\\")?;
                        start = i;
                    }
                }
                emit::put(out, doc.meter, piece.get(start..).ok_or(MemError::Overflow)?)?;
                Ok((piece.len() < tail.len()).then_some(Self::Plain(id, at + piece.len(), section)))
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Stage {
    Start,
    Visit,
    Header(usize),
    Key,
    Value,
    LineEnd,
}

pub(crate) struct IniWriter {
    stack: KVec<Group>,
    stage: Stage,
    pair: Option<(TextId, bool, Value)>,
    pending: Option<Payload>,
    json: Writer,
    wrote: bool,
}

impl IniWriter {
    pub(crate) fn new(doc: &Doc<'_>) -> Self {
        let budget = doc.values.budget();
        let style = Style { compact: true, join: true, ..Style::default() };
        Self {
            stack: KVec::new_in(budget), stage: Stage::Start, pair: None,
            pending: None, json: Writer::new(style, budget), wrote: false,
        }
    }

    fn push(&mut self, id: ObjectId, name: Option<TextId>, doc: &mut Doc<'_>) -> Result<()> {
        doc.meter.depth(self.stack.len() as u64 + 1)?;
        doc.meter.charge(doc.values.object_len(id) as u64)?;
        let mut keys = KVec::new_in(doc.values.budget());
        doc.values.keys_in_order(id, &mut keys, doc.meter)?;
        self.stack.try_push(Group { id, name, keys, at: 0, item: 0, children: false, started: false })?;
        Ok(())
    }
}

impl IniWriter {
    fn visit(&mut self, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<()> {
        let depth = self.stack.len();
        let group = self.stack.last_mut().ok_or(MemError::Overflow)?;
        let Some(&key) = group.keys.get(group.at) else {
            if group.children {
                self.stack.pop();
            } else {
                group.children = true;
                group.at = 0;
            }
            return Ok(());
        };
        let value = doc.values.object_get(group.id, key).ok_or(MemError::Overflow)?;
        if group.children {
            group.at += 1;
            if let Value::Object(id) = value { self.push(id, Some(key), doc)?; }
            return Ok(());
        }
        self.pair = Some(match value {
            Value::Array(id) => {
                doc.meter.depth(depth as u64 + 1)?;
                let Some(&item) = doc.values.array(id).get(group.item) else {
                    group.at += 1;
                    group.item = 0;
                    return Ok(());
                };
                group.item += 1;
                (key, true, item)
            }
            Value::Object(_) => { group.at += 1; return Ok(()); }
            _ => { group.at += 1; (key, false, value) }
        });
        self.stage = Stage::Key;
        if !group.started && group.name.is_some() {
            emit::put(out, doc.meter, if self.wrote { b"\n[" } else { b"[" })?;
            self.stage = Stage::Header(1);
        }
        group.started = true;
        Ok(())
    }

    pub(crate) fn poll(&mut self, root: Value, doc: &mut Doc<'_>, out: &mut KChunks,
        mut should_yield: impl FnMut() -> bool) -> Result<Option<()>> {
        while !should_yield() {
            doc.meter.charge(1)?;
            if let Some(payload) = self.pending.take() {
                self.pending = payload.step(doc, out, &mut self.json)?;
                continue;
            }
            match self.stage {
                Stage::Start => {
                    let Value::Object(id) = root else { return Ok(Some(())) };
                    self.push(id, None, doc)?;
                    self.stage = Stage::Visit;
                }
                Stage::Visit if self.stack.is_empty() => {
                    if self.wrote && !doc.options.flags.join { emit::put(out, doc.meter, b"\n")?; }
                    return Ok(Some(()));
                }
                Stage::Visit => self.visit(doc, out)?,
                Stage::Header(i) => {
                    if let Some(id) = self.stack.get(i).and_then(|g| g.name) {
                        if i > 1 { emit::put(out, doc.meter, b".")?; }
                        self.pending = Some(Payload::Plain(id, 0, true));
                        self.stage = Stage::Header(i + 1);
                    } else {
                        emit::put(out, doc.meter, b"]\n")?;
                        self.stage = Stage::Key;
                    }
                }
                Stage::Key => {
                    let (key, ..) = self.pair.ok_or(MemError::Overflow)?;
                    self.pending = Some(Payload::Inspect(key, 0));
                    self.stage = Stage::Value;
                }
                Stage::Value => {
                    let (_, array, value) = self.pair.take().ok_or(MemError::Overflow)?;
                    emit::put(out, doc.meter, if array { b"[]=" } else { b"=" })?;
                    self.pending = Some(match value {
                        Value::Text(id) => Payload::Inspect(id, 0),
                        _ => Payload::Json(value),
                    });
                    self.stage = Stage::LineEnd;
                }
                Stage::LineEnd => {
                    emit::put(out, doc.meter, b"\n")?;
                    self.wrote = true;
                    self.stage = Stage::Visit;
                }
            }
        }
        Ok(None)
    }
}

pub(crate) fn write(root: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<()> {
    let mut writer = IniWriter::new(doc);
    loop {
        if writer.poll(root, doc, out, || false)?.is_some() { return Ok(()); }
    }
}
