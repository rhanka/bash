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
    closed: bool,
}

impl Row {
    // Retain only significant bounds, even across long runs of spaces.
    fn scan(&mut self, at: usize, b: u8, header: bool) {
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
        } else if b == b'=' && key && !header {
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

fn character(tail: &[u8], quoted: bool, separators: Option<u64>) -> (char, usize) {
    if let [b'\\', b, ..] = tail {
        match b {
            b'.' if separators == Some(0) => return ('.', 2),
            _ if separators.is_some() => return ('\\', 1),
            b';' | b'#' | b'\\' => return (char::from(*b), 2),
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
    dotted: bool,
    dots: u64,
}

impl Field {
    fn new(mut span: Span, input: &[u8]) -> Self {
        let bytes = span.bytes(input);
        let quoted = bytes.len() >= 2 && matches!(bytes.first(), Some(b'"' | b'\''))
            && bytes.first() == bytes.last();
        if quoted { span.at += 1; span.end -= 1; }
        Self { span, quoted, ..Self::default() }
    }

    // The first pass decodes the field. When linking, split its decoded
    // path at unescaped dots and remove dot escapes only in the leaf.
    fn step(&mut self, input: &[u8], section: bool, buf: &mut KBytes, meter: &mut Meter)
        -> Result<Option<bool>> {
        meter.charge(BYTE_CHUNK as u64)?;
        let start = self.span.at;
        while self.span.at - start < BYTE_CHUNK {
            let tail = self.span.bytes(input);
            if tail.is_empty() { return Ok(Some(true)); }
            if section && tail.starts_with(b".") && buf.last() != Some(&b'\\') {
                self.span.at += 1;
                self.dots = self.dots.saturating_sub(1);
                return Ok(Some(false));
            }
            let (ch, width) = character(tail, self.quoted, section.then_some(self.dots));
            if !section && ch == '.' {
                self.dotted = true;
                if buf.last() != Some(&b'\\') { self.dots += 1; }
            }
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
    Link(TextId),
    Key(bool),
    Value(TextId, bool),
}

pub(crate) struct IniReader {
    at: usize,
    row: Row,
    header: Option<Row>,
    root: Option<ObjectId>,
    group: Value,
    dotted: Option<ObjectId>,
    paths: KVec<(TextId, u64)>,
    link: usize,
    depth: u64,
    pending: Option<Part>,
    field: Field,
    buf: KBytes,
}

impl IniReader {
    pub(crate) fn new(doc: &Doc<'_>) -> Self {
        Self {
            at: 0, row: Row::default(), header: None, root: None, group: Value::Null, depth: 1,
            dotted: None, paths: KVec::new_in(doc.values.budget()), link: 0,
            pending: None, field: Field::default(), buf: KBytes::new_in(doc.values.budget()),
        }
    }

    // Keep the ordinary key as a fallback until the first ']' ends the row.
    fn scan(&mut self, at: usize, b: u8) {
        if let Some(header) = &mut self.header {
            if header.closed {
                if !b.is_ascii_whitespace() { self.header = None; }
            } else if b == b']' { header.closed = true; }
            else { header.scan(at, b, true); }
        } else if b == b'[' && self.row.key.end == 0 && !self.row.comment && self.row.value.is_none() {
            self.header = Some(Row::default());
        }
        self.row.scan(at, b, false);
    }

    fn begin(&mut self, input: &[u8], doc: &mut Doc<'_>) -> Result<()> {
        let mut key = self.row.key;
        let bytes = key.bytes(input);
        if bytes.is_empty() && !self.row.comment && self.row.value.is_none() { return Ok(()); }
        if self.root.is_none() {
            doc.meter.depth(1)?;
            let id = doc.values.try_object()?;
            self.root = Some(id);
            self.group = Value::Object(id);
        }
        if bytes.is_empty() { self.row = Row::default(); return Ok(()); }
        self.pending = Some(if let Some(header) = self.header.take().filter(|h| h.closed) {
            key = header.key;
            self.group = Value::Object(self.root.ok_or(MemError::Overflow)?);
            self.depth = 1;
            Part::Section
        } else {
            let array = bytes.len() > 2 && bytes.ends_with(b"[]");
            if array { key.end -= 2; }
            Part::Key(array)
        });
        self.field = Field::new(key, input);
        Ok(())
    }

    fn assign(&self, doc: &mut Doc<'_>, key: TextId, array: bool, value: Value) -> Result<()> {
        let Value::Object(group) = self.group else {
            // A header alone leaves a truthy scalar intact. Only a write fails.
            let name = doc.values.text(key);
            let (kind, text): (&[u8], &[u8]) = match self.group {
                Value::Text(id) => (b"string", doc.values.text(id)),
                Value::Bool(true) => (b"boolean", b"true"),
                Value::Array(_) => return Ok(()), // Named array properties are invisible in JSON.
                _ => return Err(MemError::Overflow.into()),
            };
            let read_only = matches!(self.group, Value::Text(id) if name == b"length"
                || doc.values.index_key(key).is_some_and(|i| (i as usize) < doc.values.units(id)));
            let (prefix, prep): (&[u8], &[u8]) = if read_only {
                (b"Cannot assign to read only property '", b"' of ")
            } else { (b"Cannot create property '", b"' on ") };
            let mut detail = KBytes::new_in(doc.values.budget());
            for piece in [prefix, name, prep, kind, b" '", text, b"'"] {
                doc.meter.charge(piece.len() as u64)?;
                doc.meter.string((detail.len() + piece.len()) as u64)?;
                detail.try_extend_from_slice(piece)?;
            }
            return Err(QueryFail::Parse(detail));
        };
        let prior = doc.values.object_get(group, key);
        if array || matches!(prior, Some(Value::Array(_))) {
            doc.meter.depth(self.depth + 1)?;
            let id = match prior {
                Some(Value::Array(id)) => id,
                _ => {
                    doc.meter.member(false, doc.values.object_len(group))?;
                    let id = doc.values.try_array()?;
                    if let Some(old) = prior {
                        doc.meter.member(true, 0)?;
                        doc.values.try_push(id, old)?;
                    }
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
            Part::Section | Part::Link(_) => {
                let Value::Object(mut group) = self.group else { return Err(MemError::Overflow.into()) };
                let key = self.field.intern(&self.buf, doc)?;
                self.depth += 1;
                // Collect dotted sections by their full names. Attach them in first-seen
                // order only after all direct members of each parent are in place.
                if let Part::Link(path) = part {
                    if last {
                        let flat = self.dotted.ok_or(MemError::Overflow)?;
                        let v = doc.values.object_get(flat, path).ok_or(MemError::Overflow)?;
                        doc.values.try_set(group, key, v)?;
                        self.pending = None;
                        return Ok(());
                    }
                } else if self.field.dotted {
                    self.depth += self.field.dots;
                    if self.dotted.is_none() { self.dotted = Some(doc.values.try_object()?); }
                    group = self.dotted.ok_or(MemError::Overflow)?;
                    if doc.values.object_get(group, key).is_none() {
                        self.paths.try_push((key, self.field.dots))?;
                    }
                }
                doc.meter.depth(self.depth)?;
                self.group = match doc.values.object_get(group, key) {
                    Some(v @ Value::Object(_)) => v,
                    Some(v @ (Value::Bool(true) | Value::Array(_))) if last => v,
                    Some(Value::Text(id)) if last && !doc.values.text(id).is_empty() => Value::Text(id),
                    _ => {
                        doc.meter.member(false, doc.values.object_len(group))?;
                        let id = doc.values.try_object()?;
                        doc.values.try_set(group, key, Value::Object(id))?;
                        Value::Object(id)
                    }
                };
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
                let source = match part { Part::Link(path) => doc.values.text(path), _ => input };
                let link = matches!(part, Part::Link(_));
                if let Some(last) = self.field.step(source, link, &mut self.buf, doc.meter)? {
                    self.finish(part, last, input, doc)?;
                    self.buf.clear();
                }
                continue;
            }
            if self.at > input.len() {
                if let Some(&(path, dots)) = self.paths.get(self.link) {
                    self.link += 1;
                    self.group = Value::Object(self.root.ok_or(MemError::Overflow)?);
                    self.depth = 1;
                    self.field = Field { dots, ..Field::default() };
                    self.field.span.end = doc.values.text(path).len();
                    self.pending = Some(Part::Link(path));
                    continue;
                }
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
                    Some(&b) => self.scan(at, b),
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
    Plain(TextId, usize),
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
                    else if piece.len() == tail.len() { Self::Plain(id, 0) }
                    else { Self::Inspect(id, at + piece.len()) }))
            }
            Self::Plain(id, at) => {
                let tail = doc.values.text(id).get(at..).ok_or(MemError::Overflow)?;
                let piece = tail.get(..BYTE_CHUNK).unwrap_or(tail);
                doc.meter.charge(piece.len() as u64)?;
                let mut start = 0;
                for (i, &b) in piece.iter().enumerate() {
                    if matches!(b, b';' | b'#') {
                        emit::put(out, doc.meter, piece.get(start..i).ok_or(MemError::Overflow)?)?;
                        emit::put(out, doc.meter, b"\\")?;
                        start = i;
                    }
                }
                emit::put(out, doc.meter, piece.get(start..).ok_or(MemError::Overflow)?)?;
                Ok((piece.len() < tail.len()).then_some(Self::Plain(id, at + piece.len())))
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Stage {
    Start,
    Visit,
    Header(usize, usize),
    Close,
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
    header: KBytes,
    units: u64,
    wrote: bool,
}

impl IniWriter {
    pub(crate) fn new(doc: &Doc<'_>) -> Self {
        let budget = doc.values.budget();
        let style = Style { compact: true, join: true, ..Style::default() };
        Self {
            stack: KVec::new_in(budget), stage: Stage::Start, pair: None,
            pending: None, json: Writer::new(style, budget), wrote: false,
            header: KBytes::new_in(budget), units: 0,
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
            if self.wrote { emit::put(out, doc.meter, b"\n")?; }
            self.stage = Stage::Header(1, 0);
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
                Stage::Header(i, at) => {
                    if let Some(id) = self.stack.get(i).and_then(|g| g.name) {
                        // Escape literal dots before inspecting the entire joined name.
                        if at == 0 {
                            // Leading empty names disappear. After a name, even an empty child adds a dot.
                            let dot = !self.header.is_empty();
                            self.units += doc.values.units(id) as u64 + u64::from(dot);
                            doc.meter.string(self.units)?;
                            if dot { self.header.try_push(b'.')?; }
                        }
                        let tail = doc.values.text(id).get(at..).ok_or(MemError::Overflow)?;
                        let piece = tail.get(..BYTE_CHUNK).unwrap_or(tail);
                        doc.meter.charge(piece.len() as u64)?;
                        for &b in piece {
                            if b == b'.' {
                                self.units += 1;
                                doc.meter.string(self.units)?;
                                self.header.try_push(b'\\')?;
                            }
                            self.header.try_push(b)?;
                        }
                        self.stage = if piece.len() == tail.len() { Stage::Header(i + 1, 0) }
                            else { Stage::Header(i, at + piece.len()) };
                    } else if self.header.is_empty() {
                        self.stage = Stage::Key;
                    } else {
                        emit::put(out, doc.meter, b"[")?;
                        doc.meter.charge(2 * self.header.len() as u64)?;
                        let units = u32::try_from(self.units).map_err(|_| MemError::Overflow)?;
                        let id = doc.values.try_text(&self.header, units)?;
                        self.header.clear();
                        self.units = 0;
                        self.pending = Some(Payload::Inspect(id, 0));
                        self.stage = Stage::Close;
                    }
                }
                Stage::Close => {
                    emit::put(out, doc.meter, b"]\n")?;
                    self.stage = Stage::Key;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::jq_core::{Caps, JsonMode, Reader, Values};
    use crate::cmd::parts::y_format::{Csv, Read, Scan, Scanner, Write};
    use crate::fiber::Fail;
    use crate::limits::Resolved;
    use crate::mem::{Budget, LimitId};

    type Test<T = ()> = core::result::Result<T, &'static str>;

    fn budget() -> Test<Budget> {
        crate::mem::testing::reset(1 << 30);
        Budget::root(LimitId(40), 1 << 40).map_err(|_| "budget")
    }

    fn meter(b: &Budget) -> Meter {
        Meter::new(Caps::of_limits(&Resolved::of_profile(0)), b)
    }

    fn parse(input: &[u8], values: &mut Values, b: &Budget) -> Test<Value> {
        let mut reader = Reader::new(input, JsonMode::Single, b).map_err(|_| "reader")?;
        let Ok(Next::Item(v)) = reader.next(values, &mut meter(b)) else { return Err("JSON") };
        Ok(v)
    }

    fn field(values: &mut Values, obj: Value, name: &[u8]) -> Test<Value> {
        let Value::Object(id) = obj else { return Err("object") };
        let key = values.try_text(name, name.len() as u32).map_err(|_| "key")?;
        values.object_get(id, key).ok_or("missing field")
    }

    fn probes(bytes: &[u8], name: &[u8], b: &Budget) -> Test<Vec<Vec<u8>>> {
        let mut values = Values::new_in(b);
        let root = parse(bytes, &mut values, b)?;
        let Value::Array(id) = field(&mut values, root, b"steps")? else { return Err("steps") };
        values.array(id).to_vec().into_iter().map(|obj| {
            let Value::Text(s) = field(&mut values, obj, name)? else { return Err("string") };
            Ok(values.text(s).to_vec())
        }).collect()
    }

    fn limited<T>(result: Result<T>) -> Test<T> {
        result.map_err(|e| match e {
            QueryFail::Fail(Fail::CmdLimit { limit, .. }) => limit,
            _ => "unexpected failure",
        })
    }

    fn run(input: &[u8], encode: bool, limits: &[(&str, u64)], tiny: bool) -> Test<Vec<u8>> {
        let b = budget()?;
        let Ok(Scan::Ready(options)) = Scanner::default().poll(&[], &mut meter(&b), || false)
            else { return Err("defaults") };
        let mut caps = Resolved::of_profile(0);
        for &(key, n) in limits {
            if !caps.set(key, n) { return Err("limit name"); }
        }
        let mut m = Meter::new(Caps::of_limits(&caps), &b);
        let mut csv = Csv::new(&caps);
        let mut values = Values::new_in(&b);
        let mut doc = Doc { options: &options, values: &mut values, meter: &mut m, csv: &mut csv };
        let mut out = KChunks::new_in(&b);
        let ticks = 0..input.len() * 12 + 32;
        if encode {
            let root = parse(input, doc.values, &b)?;
            if tiny {
                let mut writer = IniWriter::new(&doc);
                if limited(writer.poll(root, &mut doc, &mut out, || true))?.is_some() || out.len() != 0 {
                    return Err("wrote without fuel");
                }
                for _ in ticks {
                    let mut used = false;
                    if limited(writer.poll(root, &mut doc, &mut out, || core::mem::replace(&mut used, true)))?.is_some() {
                        return Ok(out.chunks().flatten().copied().collect());
                    }
                }
                return Err("writer stalled");
            }
            let emit: Write = write;
            limited(emit(root, &mut doc, &mut out))?;
        } else {
            let root = if tiny {
                let mut reader = IniReader::new(&doc);
                if limited(reader.poll(input, &mut doc, || true))?.is_some() || reader.at != 0 {
                    return Err("read without fuel");
                }
                let mut result = None;
                for _ in ticks {
                    let mut used = false;
                    result = limited(reader.poll(input, &mut doc, || core::mem::replace(&mut used, true)))?;
                    if result.is_some() { break; }
                }
                result.ok_or("reader stalled")?
            } else {
                let decode: Read = read;
                limited(decode(input, &mut doc))?
            };
            let mut json = Writer::new(Style { compact: true, ..Style::default() }, &b);
            let mut render = meter(&b);
            while let Next::Item(()) = limited(json.poll(root, doc.values, &mut render, &mut out))? {}
        }
        Ok(out.chunks().flatten().copied().collect())
    }

    fn replay(case: &[u8], snap: &[u8], encode: bool) -> Test {
        let (inputs, outputs) = {
            let b = budget()?;
            (probes(case, b"stdin", &b)?, probes(snap, b"stdout", &b)?)
        };
        if inputs.is_empty() || inputs.len() != outputs.len() { return Err("step count"); }
        for (input, expected) in inputs.iter().zip(outputs) {
            for tiny in [false, true] {
                if run(input, encode, &[], tiny)? != expected { return Err("snapshot mismatch"); }
            }
        }
        Ok(())
    }

    #[test]
    fn pinned_input() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b3-s1/01-ini.case.json"),
            include_bytes!("../../../../test/cases/l15b3-s1/01-ini.snap.json"), false)?;
        replay(include_bytes!("../../../../test/cases/l15b3-s1/03-reader.case.json"),
            include_bytes!("../../../../test/cases/l15b3-s1/03-reader.snap.json"), false)
    }

    #[test]
    fn pinned_output() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b3-s1/02-ini-out.case.json"),
            include_bytes!("../../../../test/cases/l15b3-s1/02-ini-out.snap.json"), true)?;
        replay(include_bytes!("../../../../test/cases/l15b3-s1/04-headers.case.json"),
            include_bytes!("../../../../test/cases/l15b3-s1/04-headers.snap.json"), true)
    }

    #[test]
    fn quoting_comments_and_literal_keys() -> Test {
        let src = b"  \"a=b\" = \"hi\\n;#\" ; ignore\r\nx=one\\;two\\#3 # x\n[s.t]\nx=false\n[s.u]\nflag\n[s.t]\na=02";
        let expected = br##"{"a=b":"hi\n;#","x":"one;two#3","s":{"t":{"x":false,"a":"02"},"u":{"flag":true}}}"##;
        if run(src, false, &[], true)?.trim_ascii_end() != expected { return Err("quoted fields"); }
        if run(b"[__proto__]\nx=\xff\0$(id)", false, &[], true)? !=
            "{\"__proto__\":{\"x\":\"�\\u0000$(id)\"}}\n".as_bytes() { return Err("literal input"); }
        if run(b" \r\n", false, &[], true)? != b"null\n" { return Err("empty"); }
        Ok(())
    }

    #[test]
    fn parent_pairs_precede_children() -> Test {
        let json = br#"{"s":{"child":{"flag":true},"a":0},"b":[],"3":3,"1":"a;b","empty":{}}"#;
        let expected = b"1=a\\;b\n3=3\n\n[s]\na=0\n\n[s.child]\nflag=true\n\n";
        if run(json, true, &[], true)? != expected { return Err("section order"); }
        let long = vec![b'x'; BYTE_CHUNK * 40 - 1];
        let json = [br#"{"key":""#.as_slice(), &long, br#";z"}"#].concat();
        let ini = [b"key=".as_slice(), &long, b"\\;z\n\n"].concat();
        if run(&json, true, &[], true)? != ini || run(&ini, false, &[], true)?.trim_ascii_end() != json {
            return Err("long payload");
        }
        let json = [br#"{""#.as_slice(), &long, br#"z=":{"x":"1"}}"#].concat();
        let ini = [b"[\"".as_slice(), &long, b"z=\"]\nx=1\n\n"].concat();
        if run(&json, true, &[], true)? != ini || run(&ini, false, &[], true)?.trim_ascii_end() != json {
            return Err("long header");
        }
        if run(b"[a\\.b.c\\.d]\nx=1", false, &[], true)?.trim_ascii_end() !=
            br#"{"a\\.b":{"c.d":{"x":"1"}}}"# { return Err("escaped path"); }
        Ok(())
    }

    #[test]
    fn exact_limits_and_one_over() -> Test {
        let src = b"[a.b]\nx[]=a\nx[]=b";
        for (input, encode, name, cap) in [
            (src.as_slice(), false, "maxQueryDepth", 4),
            (src, false, "maxQueryElements", 5),
            (src, false, "maxArrayElements", 2),
            (b"k=v\nk[]=a", false, "maxArrayElements", 2),
            (b"k[]=v\nk=a", false, "maxArrayElements", 2),
            (br#"k="\ud83d\ude00""#, false, "maxStringLength", 2),
            (br#"{"x":";"}"#, true, "maxOutputSize", 6),
            (br#"{"":{"x":1}}"#, true, "maxOutputSize", 5),
            (br#"{"a":{"b":{"c":true}}}"#, true, "maxQueryDepth", 3),
        ] {
            run(input, encode, &[(name, cap)], true)?;
            if run(input, encode, &[(name, cap - 1)], true) != Err(name) { return Err(name); }
        }
        if run(&[b'#'; BYTE_CHUNK + 1], false, &[("maxWorkUnits", 1)], true) != Err("maxWorkUnits") {
            return Err("unmetered comment");
        }
        Ok(())
    }

    #[test]
    fn scalar_section_rejects_assignment() -> Test {
        let b = budget()?;
        let mut m = meter(&b);
        let Ok(Scan::Ready(options)) = Scanner::default().poll(&[], &mut m, || false)
            else { return Err("defaults") };
        let mut csv = Csv::new(&Resolved::of_profile(0));
        let mut values = Values::new_in(&b);
        let mut doc = Doc { options: &options, values: &mut values, meter: &mut m, csv: &mut csv };
        for (src, expected) in [
            ("a=5\n[a]\nx=1", "Cannot create property 'x' on string '5'"),
            ("a=true\n[a]\nflag", "Cannot create property 'flag' on boolean 'true'"),
            ("a=5\n[a]\n0=1", "Cannot assign to read only property '0' of string '5'"),
        ] {
            match read(src.as_bytes(), &mut doc) {
                Err(QueryFail::Parse(msg)) if msg.as_slice() == expected.as_bytes() => (),
                _ => return Err("scalar section diagnostic"),
            }
        }
        Ok(())
    }

    #[test]
    fn cancel_in_progress() -> Test {
        let b = budget()?;
        let before = b.used();
        {
            let Ok(Scan::Ready(options)) = Scanner::default().poll(&[], &mut meter(&b), || false)
                else { return Err("defaults") };
            let mut csv = Csv::new(&Resolved::of_profile(0));
            let mut values = Values::new_in(&b);
            let mut m = meter(&b);
            let mut doc = Doc { options: &options, values: &mut values, meter: &mut m, csv: &mut csv };
            let input = [b"[g]\nx=".as_slice(), &[b'a'; BYTE_CHUNK * 4]].concat();
            let mut reader = IniReader::new(&doc);
            for _ in 0..20 {
                let mut spent = false;
                if limited(reader.poll(&input, &mut doc, || core::mem::replace(&mut spent, true)))?.is_some() {
                    return Err("missing suspension");
                }
                if reader.buf.len() >= BYTE_CHUNK { break; }
            }
            if reader.buf.len() != BYTE_CHUNK { return Err("chunk"); }
        }
        if b.used() != before { return Err("cancelled reader retained memory"); }
        Ok(())
    }
}
