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

#[derive(Clone, Copy)]
enum State {
    Body,
    Comment,
    Cdata,
    EndTag,
    Name,
    Tag,
    Prefix(usize),
    Attribute,
    Equals(TextId),
    Quote(TextId),
    Quoted(TextId, u8),
    Close,
    Content(usize),
    Attributes(usize),
}

/// The input stays with the caller across yields. Only offsets and arena
/// IDs are retained, including while scanning either custom label.
pub(crate) struct XmlReader {
    pos: usize,
    state: State,
    token: Text,
    stack: KVec<Element>,
    root: Option<ObjectId>,
    content: Option<TextId>,
}

impl XmlReader {
    pub(crate) fn new(budget: &Budget) -> Self {
        Self {
            pos: 0, state: State::Body, token: Text::new(budget),
            stack: KVec::new_in(budget), root: None, content: None,
        }
    }

    fn top(&mut self) -> Result<&mut Element> {
        self.stack.last_mut().ok_or_else(|| MemError::Overflow.into())
    }

    fn open(&mut self, doc: &mut Doc<'_>) -> Result<()> {
        if self.token.end == 0 { return Err(invalid(doc)); }
        doc.meter.depth(self.stack.len() as u64 + 1)?;
        let name = self.token.intern(doc)?;
        self.stack.try_push(Element::new(name, doc.values.budget()))?;
        self.state = State::Tag;
        Ok(())
    }

    fn finish(&mut self, value: Value, doc: &mut Doc<'_>) -> Result<()> {
        let element = self.stack.pop().ok_or(MemError::Overflow)?;
        let depth = self.stack.len();
        let parent = if let Some(frame) = self.stack.last_mut() {
            frame.object(doc, depth)?
        } else if let Some(root) = self.root {
            root
        } else {
            let root = doc.values.try_object()?;
            self.root = Some(root);
            root
        };
        attach(parent, element.name, value, depth + 1, doc)?;
        self.state = State::Body;
        Ok(())
    }

    fn close(&mut self, doc: &mut Doc<'_>) -> Result<()> {
        let depth = self.stack.len();
        let frame = self.top()?;
        if frame.children.is_none() && frame.attributes.is_empty() {
            let value = Value::Text(frame.text.intern(doc)?);
            return self.finish(value, doc);
        }
        frame.object(doc, depth)?;
        if frame.text.end == 0 {
            self.state = State::Attributes(0);
        } else {
            doc.meter.member(false, 0)?;
            self.token.clear();
            self.state = State::Content(0);
        }
        Ok(())
    }

    fn content(&mut self, at: usize, doc: &mut Doc<'_>) -> Result<()> {
        let label = doc.options.xml_content_name.get(at..).ok_or(MemError::Overflow)?;
        let key = if let Some(key) = self.content {
            key
        } else if label.is_empty() {
            let id = self.token.intern(doc)?;
            self.content = Some(id);
            id
        } else {
            self.state = State::Content(at + self.token.push(label, false, doc)?);
            return Ok(());
        };
        let frame = self.top()?;
        let id = frame.children.ok_or(MemError::Overflow)?;
        let value = Value::Text(frame.text.intern(doc)?);
        doc.values.try_set(id, key, value)?;
        self.state = State::Attributes(0);
        Ok(())
    }

    // Attribute members were reserved when the opening tag was read.
    fn drain(&mut self, at: usize, doc: &mut Doc<'_>) -> Result<()> {
        let frame = self.top()?;
        let id = frame.children.ok_or(MemError::Overflow)?;
        if let Some(&(key, text)) = frame.attributes.get(at) {
            doc.meter.charge(1)?;
            doc.values.try_set(id, key, Value::Text(text))?;
            self.state = State::Attributes(at + 1);
            Ok(())
        } else {
            self.finish(Value::Object(id), doc)
        }
    }
}

impl XmlReader {
    /// Quoted payloads use the same scalar collector as tag names. In
    /// particular, '>' inside a value cannot terminate the opening tag.
    fn tag(&mut self, src: &[u8], doc: &mut Doc<'_>) -> Result<()> {
        use State::*;
        if let Prefix(at) = self.state {
            let rest = doc.options.xml_attribute_prefix.get(at..).ok_or(MemError::Overflow)?;
            self.state = if rest.is_empty() {
                Attribute
            } else {
                Prefix(at + self.token.push(rest, false, doc)?)
            };
            return Ok(());
        }
        let Some(&b) = src.first() else { return Err(invalid(doc)) };
        let space = b.is_ascii_whitespace();
        match self.state {
            Name if space || matches!(b, b'/' | b'>') || src.starts_with(b"?>") => {
                return self.open(doc);
            }
            Tag | Equals(_) | Quote(_) if space => {}
            Tag if b == b'>' => self.state = Body,
            Tag if src.starts_with(b"/>") || src.starts_with(b"?>") => {
                self.pos += 1;
                self.state = Close;
            }
            Tag if !matches!(b, b'=' | b'<' | b'/' | b'"' | b'\'') => {
                doc.meter.member(false, 0)?;
                self.token.clear();
                self.state = Prefix(0);
                return Ok(());
            }
            Attribute if space || b == b'=' => {
                let key = self.token.intern(doc)?;
                self.state = if space { Equals(key) } else { Quote(key) };
            }
            Equals(key) if b == b'=' => self.state = Quote(key),
            Quote(key) if matches!(b, b'"' | b'\'') => {
                self.token.clear();
                self.state = Quoted(key, b);
            }
            Quoted(key, quote) if b == quote => {
                let value = self.token.intern(doc)?;
                self.top()?.attributes.try_push((key, value))?;
                self.state = Tag;
            }
            Name | Attribute if matches!(b, b'<' | b'>' | b'/' | b'=' | b'"' | b'\'') => {
                return Err(invalid(doc));
            }
            Name | Attribute | Quoted(_, _) => {
                self.pos += self.token.push(src, false, doc)?;
                return Ok(());
            }
            _ => return Err(invalid(doc)),
        }
        self.pos += 1;
        Ok(())
    }

    fn markup(&mut self, src: &[u8], doc: &mut Doc<'_>) -> Result<()> {
        // S15 allows only these two <! forms. Reject DTDs and declarations
        // at the opener, without looking up or expanding any entity.
        let (state, width) = if src.starts_with(b"<!--") {
            (State::Comment, 4)
        } else if src.starts_with(b"<![CDATA[") {
            (State::Cdata, 9)
        } else if src.starts_with(b"<!") {
            return Err(invalid(doc));
        } else if src.starts_with(b"</") {
            (State::EndTag, 2)
        } else {
            self.token.clear();
            (State::Name, 1)
        };
        self.state = state;
        self.pos += width;
        Ok(())
    }

    fn body(&mut self, src: &[u8], doc: &mut Doc<'_>) -> Result<()> {
        use State::*;
        let Some(&b) = src.first() else { return Err(invalid(doc)) };
        match self.state {
            Body if b == b'<' => return self.markup(src, doc),
            Comment if src.starts_with(b"-->") => {
                self.pos += 3;
                self.state = Body;
            }
            Cdata if src.starts_with(b"]]>") => {
                self.pos += 3;
                self.state = Body;
            }
            // A closer ends the innermost element even on a name mismatch (01).
            EndTag if b == b'>' => {
                self.pos += 1;
                self.state = if self.stack.is_empty() { Body } else { Close };
            }
            EndTag | Comment => self.pos += 1,
            _ => {
                if let Some(frame) = self.stack.last_mut() {
                    self.pos += frame.text.push(src, true, doc)?;
                } else {
                    self.pos += 1;
                }
            }
        }
        Ok(())
    }
}

impl XmlReader {
    /// Run up to one scan chunk or one structural action per fuel check.
    /// None retains the current frame for the caller's next poll.
    pub(crate) fn poll(&mut self, input: &[u8], doc: &mut Doc<'_>,
        mut should_yield: impl FnMut() -> bool) -> Result<Option<Value>> {
        use State::*;
        while !should_yield() {
            doc.meter.charge(1)?;
            for _ in 0..BYTE_CHUNK / 4 {
                let src = input.get(self.pos..).ok_or(MemError::Overflow)?;
                match self.state {
                    Body if src.is_empty() => {
                        if self.stack.is_empty() {
                            let root = self.root.map_or(Value::Null, Value::Object);
                            return Ok(Some(root));
                        }
                        // EOF also closes incomplete elements, one at a time.
                        self.state = Close;
                    }
                    Body | EndTag | Comment | Cdata => self.body(src, doc)?,
                    Close => self.close(doc)?,
                    Content(at) => self.content(at, doc)?,
                    Attributes(at) => self.drain(at, doc)?,
                    _ => self.tag(src, doc)?,
                }
                if matches!(self.state, Close | Tag | Attributes(_)) { break; }
            }
        }
        Ok(None)
    }
}

/// L15b-1 Read entry point for the XML/TOML dispatcher. Frames with
/// cooperative fuel can keep XmlReader and call poll directly.
pub(crate) fn read(input: &[u8], doc: &mut Doc<'_>) -> Result<Value> {
    XmlReader::new(doc.values.budget()).poll(input, doc, || false)?
        .ok_or_else(|| MemError::Overflow.into())
}
