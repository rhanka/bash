//! L15b-2 X1. XML events feed the invocation's ordered jq arena directly.
use super::y_format::Doc;
use crate::cmd::jq_core::{json, ObjectId, QueryFail, TextId, Value};
use crate::fiber::BYTE_CHUNK;
use crate::mem::{Budget, KBytes, KMap, KVec, MemError};

type Result<T> = core::result::Result<T, QueryFail>;

fn invalid(doc: &mut Doc<'_>) -> QueryFail {
    let detail = b"Invalid XML document";
    if let Err(fail) = doc.meter.charge(detail.len() as u64)
        .and_then(|_| doc.meter.string(detail.len() as u64)) {
        return fail;
    }
    json::build(doc.values.budget(), |p| p.bytes(detail))
}

/// Track the start of this segment and the last retained byte and UTF-16
/// unit counts. A segment boundary never needs to scan backwards.
struct Text {
    bytes: KBytes,
    units: u64,
    start: usize,
    end: usize,
    kept: u64,
}

impl Text {
    fn new(budget: &Budget) -> Self {
        Self { bytes: KBytes::new_in(budget), units: 0, start: 0, end: 0, kept: 0 }
    }

    fn clear(&mut self) {
        self.bytes.clear();
        self.units = 0;
        self.start = 0;
        self.end = 0;
        self.kept = 0;
    }

    fn next_segment(&mut self) {
        self.bytes.truncate(self.end);
        self.units = self.kept;
        self.start = self.end;
    }

    // Normalize XML payloads before counting units. Custom labels stay literal.
    fn payload(&mut self, src: &[u8], trim: bool, doc: &mut Doc<'_>) -> Result<usize> {
        if src.starts_with(b"\r") {
            self.push(b"\n", trim, doc)?;
            return Ok(1 + usize::from(src.get(1) == Some(&b'\n')));
        }
        self.push(src, trim, doc)
    }

    fn push(&mut self, src: &[u8], trim: bool, doc: &mut Doc<'_>) -> Result<usize> {
        let head = src.get(..4).unwrap_or(src);
        let ch = head.utf8_chunks().next().and_then(|c| c.valid().chars().next())
            .ok_or_else(|| invalid(doc))?;
        let space = trim && (ch == '\u{feff}' || (ch != '\u{85}' && ch.is_whitespace()));
        if !space || self.end != self.start {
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
    deepest: u64,
    attributes: KVec<(TextId, TextId)>,
}

impl Element {
    fn new(name: TextId, budget: &Budget) -> Self {
        Self {
            name, text: Text::new(budget), children: None, deepest: 0,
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
fn attach(parent: ObjectId, key: TextId, value: Value, mut deepest: u64,
    depths: &mut KMap<ObjectId, u64>, doc: &mut Doc<'_>) -> Result<u64> {
    doc.meter.charge(1)?;
    let array = match doc.values.object_get(parent, key) {
        None => {
            doc.meter.member(false, 0)?;
            if let Value::Object(id) = value {
                depths.try_insert(id, deepest)?;
            }
            doc.values.try_set(parent, key, value)?;
            return Ok(deepest);
        }
        Some(Value::Array(id)) => {
            doc.meter.depth(deepest + 1)?;
            doc.meter.member(true, doc.values.array(id).len())?;
            id
        }
        Some(first) => {
            // Promotion also moves every container in the first subtree
            // one level deeper. Check both before growing the array.
            if let Value::Object(id) = first {
                deepest = deepest.max(depths.remove(&id).ok_or(MemError::Overflow)?);
            }
            doc.meter.depth(deepest + 1)?;
            doc.meter.member(true, 0)?;
            doc.meter.member(true, 1)?;
            let id = doc.values.try_array()?;
            doc.values.try_push(id, first)?;
            doc.values.try_set(parent, key, Value::Array(id))?;
            id
        }
    };
    doc.values.try_push(array, value)?;
    Ok(deepest + 1)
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
    Equals,
    Quote,
    Quoted(TextId, u8),
    SkipQuoted(u8),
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
    depths: KMap<ObjectId, u64>,
    content: Option<TextId>,
}

impl XmlReader {
    pub(crate) fn new(budget: &Budget) -> Self {
        Self {
            pos: 0, state: State::Body, token: Text::new(budget),
            stack: KVec::new_in(budget), root: None, content: None, depths: KMap::new_in(budget),
        }
    }

    fn top(&mut self) -> Result<&mut Element> {
        self.stack.last_mut().ok_or_else(|| MemError::Overflow.into())
    }

    fn open(&mut self, doc: &mut Doc<'_>) -> Result<()> {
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
        let level = depth as u64 + 1 + u64::from(matches!(value, Value::Object(_)));
        let deepest = attach(parent, element.name, value, level.max(element.deepest),
            &mut self.depths, doc)?;
        if let Some(frame) = self.stack.last_mut() {
            frame.deepest = frame.deepest.max(deepest);
        }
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
        let empty_end = src.starts_with(b"/>") || src.starts_with(b"?>");
        match self.state {
            // A slash belongs to the name unless it closes the tag.
            Name if space || b == b'>' || empty_end => return self.open(doc),
            Tag | Equals | Quote if space => {}
            Tag | Equals | Quote | Attribute if b == b'>' => self.state = Body,
            Tag | Equals | Quote | Attribute if empty_end => {
                self.pos += 1;
                self.state = Close;
            }
            Attribute if space || b == b'=' => {
                self.state = if space { Equals } else { Quote };
            }
            Equals if b == b'=' => self.state = Quote,
            Quote if matches!(b, b'"' | b'\'') => {
                doc.meter.member(false, 0)?;
                let key = self.token.intern(doc)?;
                self.token.clear();
                self.state = Quoted(key, b);
            }
            Tag | Equals | Attribute if matches!(b, b'"' | b'\'') => self.state = SkipQuoted(b),
            SkipQuoted(quote) if b == quote => self.state = Tag,
            SkipQuoted(_) => {}
            // A bare name or unquoted value contributes no member. Start the
            // next candidate at the current byte, including after a missing quote.
            Tag | Equals | Quote if !matches!(b, b'=' | b'<') => {
                self.token.clear();
                self.state = Prefix(0);
                return Ok(());
            }
            Quoted(key, quote) if b == quote => {
                let value = self.token.intern(doc)?;
                self.top()?.attributes.try_push((key, value))?;
                self.state = Tag;
            }
            Name | Attribute if matches!(b, b'<' | b'=' | b'"' | b'\'') => {
                return Err(invalid(doc));
            }
            Quoted(_, _) => {
                self.pos += self.token.payload(src, true, doc)?;
                return Ok(());
            }
            Name | Attribute => {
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
        // Comments are transparent even to internal spaces.
        if !matches!(state, State::Comment) {
            if let Some(frame) = self.stack.last_mut() { frame.text.next_segment(); }
        }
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
                if let Some(frame) = self.stack.last_mut() { frame.text.next_segment(); }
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
                    self.pos += frame.text.payload(src, matches!(self.state, Body), doc)?;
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
        for _ in 0..32 {
            if should_yield() { break; }
            doc.meter.charge(1)?;
            let start = self.pos;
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
                // A CDATA opener consumes nine bytes in one transition.
                if self.pos - start > BYTE_CHUNK - 9 || matches!(self.state, Close | Tag | Attributes(_)) {
                    break;
                }
            }
        }
        Ok(None)
    }
}

/// L15b-1 Read entry point for the XML/TOML dispatcher. Frames with
/// cooperative fuel can keep XmlReader and call poll directly.
pub(crate) fn read(input: &[u8], doc: &mut Doc<'_>) -> Result<Value> {
    let mut reader = XmlReader::new(doc.values.budget());
    loop {
        if let Some(root) = reader.poll(input, doc, || false)? { return Ok(root); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::y_format::{Csv, Read, Scan, Scanner};
    use crate::cmd::jq_core::{Caps, JsonMode, Meter, Next, Reader, Style, Values, Writer};
    use crate::fiber::Fail;
    use crate::limits::Resolved;
    use crate::mem::{KChunks, LimitId};
    use crate::util::bytes_in;

    type Test<T = ()> = core::result::Result<T, &'static str>;

    fn budget() -> Test<Budget> {
        crate::mem::testing::reset(1 << 30);
        Budget::root(LimitId(40), 1 << 40).map_err(|_| "root budget")
    }

    fn field(values: &mut Values, object: Value, key: &[u8]) -> Test<Value> {
        let Value::Object(id) = object else { return Err("fixture object") };
        let key = values.try_text(key, key.len() as u32).map_err(|_| "key")?;
        values.object_get(id, key).ok_or("missing field")
    }

    fn bytes<'a>(values: &'a mut Values, object: Value, key: &[u8]) -> Test<&'a [u8]> {
        let Value::Text(id) = field(values, object, key)? else { return Err("fixture text") };
        Ok(values.text(id))
    }

    fn steps(data: &[u8], values: &mut Values, meter: &mut Meter) -> Test<Vec<Value>> {
        let mut reader = Reader::new(data, JsonMode::Single, values.budget()).map_err(|_| "json")?;
        let Ok(Next::Item(root)) = reader.next(values, meter) else { return Err("fixture") };
        let Value::Array(id) = field(values, root, b"steps")? else { return Err("steps") };
        Ok(values.array(id).to_vec())
    }

    fn render(root: Value, doc: &mut Doc<'_>) -> Test<Vec<u8>> {
        let budget = doc.values.budget();
        let style = Style { compact: doc.options.flags.compact, ..Style::default() };
        let mut writer = Writer::new(style, budget);
        let mut out = KChunks::new_in(budget);
        while let Next::Item(()) = writer.poll(root, doc.values, doc.meter, &mut out)
            .map_err(|_| "JSON rendering")? {}
        Ok(out.chunks().flatten().copied().collect())
    }

    fn replay(case: &[u8], snapshot: &[u8], count: usize) -> Test {
        let budget = budget()?;
        let limits = Resolved::of_profile(0);
        let mut meter = Meter::new(Caps::of_limits(&limits), &budget);
        let mut fixtures = Values::new_in(&budget);
        let inputs = steps(case, &mut fixtures, &mut meter)?;
        let outputs = steps(snapshot, &mut fixtures, &mut meter)?;
        if inputs.len() != count || outputs.len() != count { return Err("probe count"); }
        for (input, expected) in inputs.into_iter().zip(outputs) {
            let script = bytes(&mut fixtures, input, b"script")?.strip_prefix(b"yq ").ok_or("argv")?;
            let args = script.split(|&b| b == b' ').map(|s| bytes_in(s, &budget))
                .collect::<core::result::Result<Vec<_>, _>>().map_err(|_| "arguments")?;
            let Ok(Scan::Ready(options)) = Scanner::default().poll(&args, &mut meter, || false)
                else { return Err("scan") };
            let mut doc = Doc { options: &options, values: &mut Values::new_in(&budget),
                meter: &mut meter, csv: &mut Csv::new(&limits) };
            let decode: Read = read;
            let root = decode(bytes(&mut fixtures, input, b"stdin")?, &mut doc)
                .map_err(|_| "XML input")?;
            if render(root, &mut doc)? != bytes(&mut fixtures, expected, b"stdout")?
                || field(&mut fixtures, expected, b"exitCode")? != Value::Num(0.0)
                || !bytes(&mut fixtures, expected, b"stderr")?.is_empty() {
                return Err("XML probe mismatch");
            }
        }
        Ok(())
    }

    #[test]
    fn recorded_xml() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b2-s1/01-xml.case.json"),
            include_bytes!("../../../../test/cases/l15b2-s1/01-xml.snap.json"), 7)
    }

    #[test]
    fn recorded_attributes() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b2-s1/02-attributes.case.json"),
            include_bytes!("../../../../test/cases/l15b2-s1/02-attributes.snap.json"), 4)
    }

    #[test]
    fn recorded_values() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b2-s1/03-values.case.json"),
            include_bytes!("../../../../test/cases/l15b2-s1/03-values.snap.json"), 9)
    }

    #[test]
    fn recorded_segments() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b2-s1/04-segments.case.json"),
            include_bytes!("../../../../test/cases/l15b2-s1/04-segments.snap.json"), 9)
    }

    #[test]
    fn recorded_loose_attributes() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b2-s1/05-loose-attributes.case.json"),
            include_bytes!("../../../../test/cases/l15b2-s1/05-loose-attributes.snap.json"), 8)
    }

    #[test]
    fn recorded_delimiters() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b2-s1/06-delimiters.case.json"),
            include_bytes!("../../../../test/cases/l15b2-s1/06-delimiters.snap.json"), 8)
    }

    fn with_doc(check: impl FnOnce(&mut Doc<'_>, Caps) -> Test) -> Test {
        let budget = budget()?;
        let limits = Resolved::of_profile(0);
        let caps = Caps::of_limits(&limits);
        let mut meter = Meter::new(caps, &budget);
        let Ok(Scan::Ready(options)) = Scanner::default().poll(&[], &mut meter, || false)
            else { return Err("defaults") };
        check(&mut Doc { options: &options, values: &mut Values::new_in(&budget),
            meter: &mut meter, csv: &mut Csv::new(&limits) }, caps)
    }

    fn boundary(doc: &mut Doc<'_>, caps: Caps, input: &[u8], over: &[u8], name: &str) -> Test {
        *doc.meter = Meter::new(caps, doc.values.budget());
        read(input, doc).map_err(|_| "rejected at cap")?;
        *doc.meter = Meter::new(caps, doc.values.budget());
        match read(over, doc) {
            Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) if limit == name => Ok(()),
            _ => Err("wrong limit above cap"),
        }
    }

    #[test]
    fn collection_and_text_caps() -> Test {
        with_doc(|doc, caps| {
            boundary(doc, Caps { array: 2, ..caps }, b"<a/><a/>", b"<a/><a/><a/>", "maxArrayElements")?;
            boundary(doc, Caps { elements: 3, ..caps }, b"<a/><a/>", b"<a/><a/><b/>", "maxQueryElements")?;
            boundary(doc, Caps { elements: 2, ..caps }, b"<a x='1'/>", b"<a x='1'>x</a>", "maxQueryElements")?;
            boundary(doc, Caps { elements: 2, ..caps }, b"<r a=1 b c='2'/>",
                b"<r a=1 b c='2' d='3'/>", "maxQueryElements")?;
            boundary(doc, Caps { string: 3, ..caps }, b"<r a='1'/>", b"<r ab='1'/>", "maxStringLength")?;
            boundary(doc, Caps { string: 2, ..caps }, "<r>🦀</r>".as_bytes(),
                "<r>🦀x</r>".as_bytes(), "maxStringLength")?;
            boundary(doc, Caps { string: 3, ..caps }, b"<r a='x\r\ny'/>",
                b"<r a='x\r\nyz'/>", "maxStringLength")?;
            boundary(doc, Caps { string: 4, ..caps }, b"<r>a  <![CDATA[ b ]]> </r>",
                b"<r>a  <![CDATA[ b ]]> c</r>", "maxStringLength")?;
            let payload = "x".repeat(BYTE_CHUNK * 8);
            let cdata = |extra: &str| ["<a><![CDATA[", &payload, extra, "]]></a>"].concat();
            boundary(doc, Caps { string: payload.len() as u64, ..caps },
                cdata("").as_bytes(), cdata("x").as_bytes(), "maxStringLength")?;
            boundary(doc, Caps { work: 1, ..caps }, b"", cdata("").as_bytes(), "maxWorkUnits")
        })
    }

    #[test]
    fn depth_on_open_and_implicit_close() -> Test {
        with_doc(|doc, caps| {
            let deep = b"<n>".repeat(1000);
            boundary(doc, Caps { depth: 1000, ..caps }, &deep, &b"<n>".repeat(1001), "maxQueryDepth")?;
            boundary(doc, Caps { depth: 1, ..caps }, b"<a/>", b"<a x='1'/>", "maxQueryDepth")?;
            boundary(doc, Caps { depth: 1, ..caps }, b"<a/>", b"<a/><a/>", "maxQueryDepth")?;
            boundary(doc, Caps { depth: 3, ..caps }, b"<a><b><c/></b></a><d/><d/>",
                b"<a><b><c/></b></a><a/>", "maxQueryDepth")?;
            boundary(doc, Caps { depth: 3, ..caps }, b"<a/><a/><a><b/></a>",
                b"<a/><a/><a><b><c/></b></a>", "maxQueryDepth")
        })
    }

    #[test]
    fn reject_declarations_without_resolution() -> Test {
        with_doc(|doc, _| {
            for input in [
                b"<!DOCTYPE x SYSTEM 'file:///secret'><x/>".as_slice(),
                b"<!DOCTYPE a [<!ENTITY x 'boom'>]><a>&x;</a>",
                b"<r><!ENTITY x SYSTEM 'https://example.invalid'></r>",
                b"<r>\xff</r>", b"<r a='bad>", b"<r><![CDATA[", b"<?pi 'bad?>",
            ] {
                if !matches!(read(input, doc), Err(QueryFail::Parse(s)) if s.as_slice() == b"Invalid XML document") {
                    return Err("expected XML parse failure");
                }
            }
            if read(b" \n", doc).ok() != Some(Value::Null) { return Err("blank input"); }
            Ok(())
        })
    }

    #[test]
    fn cancel_during_dense_markup() -> Test {
        with_doc(|doc, _| {
            let input = ["<r>", &"<![CDATA[]]>".repeat(2048), "</r>"].concat();
            let mut reader = XmlReader::new(doc.values.budget());
            if !matches!(reader.poll(input.as_bytes(), doc, || false), Ok(None)) {
                return Err("poll did not yield");
            }
            let mark = reader.pos;
            let mut spent = false;
            let result = reader.poll(input.as_bytes(), doc, || core::mem::replace(&mut spent, true));
            if !matches!(result, Ok(None)) || reader.pos - mark > BYTE_CHUNK {
                return Err("unbounded markup scan");
            }
            let used = doc.values.budget().used();
            drop(reader);
            if doc.values.budget().used() >= used { return Err("frame retained after cancellation"); }
            Ok(())
        })
    }

    #[test]
    fn tiny_fuel_and_cancellation() -> Test {
        with_doc(|doc, _| {
            let long = "雪".repeat(BYTE_CHUNK * 3);
            let input = ["<r z = '", &long, "' a=\"x>y\"> before <!--", &long,
                "--><a>1</a><b/><a>2</a><![CDATA[ ", &long, " ]]><a>3</a> after </r>"].concat();
            let mut reader = XmlReader::new(doc.values.budget());
            let mut polls = 0;
            let root = loop {
                let mark = reader.pos;
                if !matches!(reader.poll(input.as_bytes(), doc, || true), Ok(None)) || reader.pos != mark {
                    return Err("cancelled poll made progress");
                }
                let mut used = false;
                let result = reader.poll(input.as_bytes(), doc, || core::mem::replace(&mut used, true))
                    .map_err(|_| "resume")?;
                if reader.pos.saturating_sub(mark) > BYTE_CHUNK { return Err("scan exceeded fuel"); }
                polls += 1;
                if let Some(value) = result { break value; }
                if polls > input.len() { return Err("stalled reader"); }
            };
            let r = field(doc.values, root, b"r")?;
            if bytes(doc.values, r, b"+content")? != ["before ", &long, " after"].concat().as_bytes()
                || bytes(doc.values, r, b"+@z")? != long.as_bytes()
                || bytes(doc.values, r, b"+@a")? != b"x>y" {
                return Err("mixed content or quoted attribute");
            }
            let Value::Array(a) = field(doc.values, r, b"a")? else { return Err("array") };
            let items = doc.values.array(a).iter().filter_map(|item| match item {
                Value::Text(id) => Some(doc.values.text(*id)),
                _ => None,
            });
            if !items.eq([b"1".as_slice(), b"2", b"3"]) { return Err("sibling order"); }
            Ok(())
        })
    }
}
