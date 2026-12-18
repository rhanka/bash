//! YAML block collections, document boundaries and anchor resolution.
use super::y_block::{Alias, Anchors, Binding, Block, Node};
use super::y_flow::{Flow, Problem};
use super::y_format::Doc;
use crate::cmd::jq_core::{ArrayId, Caps, ObjectId, QueryFail, TextId, Value};
use crate::fiber::BYTE_CHUNK;
use crate::mem::{KBytes, KMap, KVec, MemError};
use crate::num::next_utf8_recovery;

type Read<T> = Result<T, QueryFail>;

// The JSON property name of an explicit flow key uses spaced YAML
// delimiters. Retain the original scalar quoting inside the collection.
struct KeyText {
    at: usize,
    bytes: KBytes,
    units: u64,
    quote: u8,
    escape: bool,
    space: bool,
    comment: bool,
}

impl KeyText {
    fn new(at: usize, doc: &Doc<'_>) -> Self {
        Self { at, bytes: KBytes::new_in(doc.values.budget()), units: 0,
            quote: 0, escape: false, space: false, comment: false }
    }

    #[inline(never)]
    fn poll(&mut self, input: &[u8], doc: &mut Doc<'_>) -> Read<Option<TextId>> {
        let end = self.at.saturating_add(BYTE_CHUNK);
        while self.at < end {
            let rest = input.get(self.at..).ok_or(MemError::Overflow)?;
            let Some(&b) = rest.first() else {
                doc.meter.charge(self.bytes.len() as u64 * 2)?;
                let units = u32::try_from(self.units).map_err(|_| MemError::Overflow)?;
                return Ok(Some(doc.values.try_text(&self.bytes, units)?));
            };
            let (cp, n) = next_utf8_recovery(rest);
            self.at += n;
            let mut pad = false;
            if self.quote != 0 {
                if self.escape { self.escape = false; }
                else if b == self.quote { self.quote = 0; }
                else if self.quote == b'"' && b == b'\\' { self.escape = true; }
            } else {
                if matches!(b, b'\n' | b'\r') { self.comment = false; }
                if b == b'#' && self.space { self.comment = true; }
                if self.comment { continue; }
                if b.is_ascii_whitespace() { self.space = true; continue; }
                let close = matches!(b, b']' | b'}');
                if close && self.bytes.last() == Some(&b',') {
                    self.bytes.pop();
                    self.units = self.units.saturating_sub(1);
                }
                let open = matches!(self.bytes.last(), Some(b'[' | b'{'));
                pad = if close { !open } else { b != b',' && self.space };
                self.space = matches!(b, b'[' | b'{' | b',');
                if matches!(b, b'\'' | b'"') { self.quote = b; }
            }
            self.units += 1 + u64::from(cp > 0xffff) + u64::from(pad);
            doc.meter.string(self.units)?;
            if pad { self.bytes.try_push(b' ')?; }
            self.bytes.try_extend_from_slice(rest.get(..n).ok_or(MemError::Overflow)?)?;
        }
        Ok(None)
    }
}

struct Frame {
    node: Node,
    indent: usize,
    start: usize,
    binding: Option<Binding>,
    key: Option<TextId>,
    pending: bool,
    explicit: bool,
    flow: bool,
}

impl Frame {
    fn list(&self) -> bool { matches!(self.node.value, Value::Array(_)) }
}

#[derive(Clone, Copy, PartialEq)]
enum Gap { Line, Value, Compact(usize), After, Item, Comma }

enum Phase {
    Probe,
    Gap(Gap),
    Name(bool, u64),
    Resolve(TextId),
    Alias(Alias),
    Header(usize),
    Block(Block),
    Tag(bool),
    Delimit,
    Token(Flow, usize),
    KeyText(KeyText),
    Layout(Node, usize, bool),
    Parsed(Node),
    Error(Problem, usize),
    Done,
}

pub(crate) struct YamlReader {
    frames: KVec<Frame>,
    anchors: Anchors,
    caps: Caps,
    binding: Option<Binding>,
    anchor: usize,
    typed: KMap<(ObjectId, TextId), bool>,
    root: Option<Value>,
    stream: Option<ArrayId>,
    started: bool,
    ended: bool,
    links: bool,
    phase: Phase,
    comment: bool,
    tab: Option<usize>,
    compact: Option<(usize, usize)>,
    line: usize,
    at: usize,
    start: usize,
}

fn separated(src: &[u8], token: &[u8]) -> bool {
    src.strip_prefix(token).is_some_and(|s| s.first().is_none_or(u8::is_ascii_whitespace))
}

const COMMENT: &[u8] = b"Comments must be separated from other tokens by white space characters";
const MULTIPLE: &[u8] = b"Source contains multiple documents; please use YAML.parseAllDocuments()";
const IMPLICIT: &[u8] = b"Implicit map keys need to be followed by map values";
const NESTED: &[u8] = b"Nested mappings are not allowed in compact mappings";
const TABS: &[u8] = b"Tabs are not allowed as indentation";
const ALIGN: &[u8] = b"All mapping items must start at the same column";

impl YamlReader {
    pub(crate) fn new(doc: &Doc<'_>, caps: Caps) -> Self {
        let budget = doc.values.budget();
        Self {
            frames: KVec::new_in(budget), anchors: Anchors::new(budget, caps), caps,
            binding: None, anchor: 0, typed: KMap::new_in(budget), root: None, stream: None,
            started: false, ended: false, links: false, phase: Phase::Probe,
            comment: false, tab: None, compact: None, line: 0, at: 0, start: 0,
        }
    }

    fn error(&mut self, detail: &'static [u8], at: usize) {
        self.phase = Phase::Error(Problem::new(detail, at), 1);
    }

    fn nested(&mut self, at: usize, width: usize) {
        self.phase = Phase::Error(Problem::new(if width == 0 { NESTED } else { TABS }, at), width);
    }

    fn span(&mut self, detail: &'static [u8], at: usize, rest: &[u8]) {
        let line = rest.get(..rest.len().min(80)).unwrap_or_default().split(|b| matches!(b, b'\r' | b'\n')).next().unwrap_or_default();
        let width = crate::cmd::support::utf8::utf16_len(line) as usize;
        self.phase = Phase::Error(Problem::new(detail, at), width);
    }

    fn depth(&self) -> u64 { self.frames.len() as u64 + u64::from(self.stream.is_some()) }

    fn open(&mut self, list: bool, flow: bool, doc: &mut Doc<'_>) -> Read<()> {
        doc.meter.depth(self.depth() + 1)?;
        let value = if list { Value::Array(doc.values.try_array()?) }
            else { Value::Object(doc.values.try_object()?) };
        self.frames.try_push(Frame {
            node: Node::new(value), start: self.start, indent: self.start.saturating_sub(self.line),
            binding: self.binding.take(), key: None, pending: false, explicit: false, flow,
        })?;
        Ok(())
    }

    fn attach(&mut self, node: Node, doc: &mut Doc<'_>) -> Read<()> {
        if let Some(binding) = self.binding.take() {
            self.anchors.finish(binding, node, doc.meter)?;
        }
        let Some(parent) = self.frames.last_mut() else {
            self.root = Some(node.value);
            return Ok(());
        };
        match parent.node.value {
            Value::Array(id) => {
                parent.node.member(node, doc.values.array(id).len(), doc.meter)?;
                doc.values.try_push(id, node.value)?;
            }
            Value::Object(id) => {
                let key = parent.key.take().ok_or(MemError::Overflow)?;
                parent.node.member(node, doc.values.object_len(id), doc.meter)?;
                doc.values.try_set(id, key, node.value)?;
            }
            _ => return Err(MemError::Overflow.into()),
        }
        parent.pending = false;
        parent.explicit = false;
        Ok(())
    }

    fn close(&mut self, doc: &mut Doc<'_>) -> Read<()> {
        let frame = self.frames.pop().ok_or(MemError::Overflow)?;
        self.binding = frame.binding;
        if frame.flow && self.frames.last().is_some_and(|f| !f.flow) {
            self.start = frame.start;
            self.complete(frame.node);
        } else {
            self.attach(frame.node, doc)?;
            if frame.flow { self.after(); }
        }
        Ok(())
    }

    fn after(&mut self) {
        let flow = self.frames.last().is_some_and(|f| f.flow);
        self.phase = Phase::Gap(if flow { Gap::Comma } else { Gap::After });
    }

    // Consume at most one pending slot or close one frame. Revisit the same
    // source offset on the next tick, including on a many-level dedent.
    fn unwind(&mut self, doc: &mut Doc<'_>) -> Read<()> {
        match self.frames.last() {
            Some(f) if f.pending => self.attach(Node::new(Value::Null), doc),
            Some(f) if f.explicit => self.key(Value::Null, false, doc),
            _ => self.close(doc),
        }
    }

    fn boundary(&mut self, eof: bool, end: bool, doc: &mut Doc<'_>) -> Read<()> {
        if !self.frames.is_empty() { return self.unwind(doc); }
        if self.started && !self.ended && self.root.is_none() {
            self.attach(Node::new(Value::Null), doc)?;
        }
        if self.started && !eof && !end && self.stream.is_none() {
            self.error(MULTIPLE, self.at);
            return Ok(());
        }
        if let Some(id) = self.stream {
            if self.started && !self.ended {
                doc.meter.member(true, doc.values.array(id).len())?;
                doc.values.try_push(id, self.root.take().unwrap_or(Value::Null))?;
            }
            if eof { self.root = Some(Value::Array(id)); }
        }
        if eof {
            self.phase = Phase::Done;
        } else {
            self.anchors = Anchors::new(doc.values.budget(), self.caps);
            self.started = true;
            self.ended = end;
            self.at += 3;
            self.phase = Phase::Gap(if end { Gap::After } else { Gap::Value });
        }
        Ok(())
    }

    #[inline(never)]
    fn line(&mut self, rest: &[u8], doc: &mut Doc<'_>) -> Read<bool> {
        let indent = self.at.saturating_sub(self.line);
        let end = indent == 0 && separated(rest, b"...");
        if rest.is_empty() || end || (indent == 0 && separated(rest, b"---")) {
            self.boundary(rest.is_empty(), end, doc)?;
            return Ok(false);
        }
        if let Some(at) = self.tab.take().filter(|_| !self.frames.is_empty()) {
            self.error(TABS, at);
            return Ok(false);
        }
        self.started = true;
        let dash = separated(rest, b"-");
        if let Some(top) = self.frames.last_mut() {
            if top.explicit && !top.pending {
                if indent > top.indent { return Ok(true); }
                self.key(Value::Null, false, doc)?;
                if matches!(self.phase, Phase::Gap(_)) { self.phase = Phase::Gap(Gap::Line); }
                return Ok(false);
            }
            if top.explicit && top.pending && indent == top.indent && separated(rest, b":") {
                top.explicit = false;
                self.at += 1;
                self.phase = Phase::Gap(Gap::Value);
                return Ok(false);
            }
            if top.pending {
                if indent > top.indent || (indent == top.indent && dash && !top.list()) { return Ok(true); }
            } else if indent > top.indent {
                let message = if top.list() { b"Sequence item without - indicator".as_slice() } else { ALIGN };
                self.error(message, self.line);
                return Ok(false);
            } else if indent == top.indent && top.list() == dash {
                return Ok(true);
            }
            self.unwind(doc)?;
            return Ok(false);
        }
        if self.ended && self.stream.is_none() {
            self.span(MULTIPLE, self.at, rest);
            return Ok(false);
        }
        if self.root.is_some() || self.ended {
            self.error(ALIGN, self.line);
            return Ok(false);
        }
        Ok(true)
    }

    // Skip comments only between tokens. A plain scalar owns unseparated '#'.
    #[inline(never)]
    fn skip(&mut self, input: &[u8], mut gap: Gap) -> Option<Gap> {
        for _ in 0..BYTE_CHUNK {
            match input.get(self.at) {
                Some(b'\t') if matches!(gap, Gap::Line | Gap::Compact(_)) => { self.tab.get_or_insert(self.at); }
                Some(b' ' | b'\t') => {}
                Some(b'#') if !self.comment && self.at > self.line
                    && !input.get(self.at - 1).is_some_and(u8::is_ascii_whitespace) => {
                    self.span(COMMENT, self.at, input.get(self.at..).unwrap_or_default());
                    return None;
                }
                Some(b'#') => self.comment = true,
                Some(b'\n' | b'\r') => {
                    self.comment = false;
                    self.tab = None;
                    self.line = self.at + 1;
                    if !self.frames.last().is_some_and(|f| f.flow) { gap = Gap::Line; }
                }
                Some(_) if self.comment => {}
                _ => {
                    self.phase = Phase::Gap(gap);
                    return Some(gap);
                }
            }
            self.at += 1;
        }
        self.phase = Phase::Gap(gap);
        None
    }

    #[inline(never)]
    fn key(&mut self, value: Value, colon: bool, doc: &mut Doc<'_>) -> Read<()> {
        // A property on the key line belongs to the scalar. An anchor on
        // the preceding line belongs to the collection opened below.
        if let Some(binding) = self.binding.take_if(|_| self.anchor >= self.line) {
            self.anchors.finish(binding, Node::new(value), doc.meter)?;
            self.start = self.anchor;
        }
        if self.frames.last().is_none_or(|f| !f.flow && f.pending) { self.open(false, false, doc)?; }
        let frame = self.frames.last_mut().ok_or(MemError::Overflow)?;
        let Value::Object(id) = frame.node.value else {
            self.error(ALIGN, self.start);
            return Ok(());
        };
        if frame.pending {
            self.error(b"Unexpected : in flow map", self.at);
            return Ok(());
        }
        let number;
        let key = if let Value::Text(id) = value { id } else {
            let bytes: &[u8] = match value {
                Value::Null => b"",
                Value::Bool(true) => b"true",
                Value::Bool(false) => b"false",
                Value::Num(n) => {
                    number = crate::num::f64_to_js_text(n, doc.values.budget())?;
                    number.as_str().as_bytes()
                }
                _ => {
                    self.error(b"Expected a scalar key", self.start);
                    return Ok(());
                }
            };
            doc.meter.string(bytes.len() as u64)?;
            doc.meter.charge(bytes.len() as u64 * 2)?;
            doc.values.try_text(bytes, bytes.len() as u32)?
        };
        // A typed YAML key and its quoted spelling can share a JSON slot.
        let present = doc.values.object_get(id, key).is_some();
        let duplicate = match (self.typed.get_mut(&(id, key)), value) {
            (None, Value::Text(_)) => present,
            (Some(seen), Value::Text(_)) => core::mem::replace(seen, true),
            (Some(_), Value::Num(n)) => !n.is_nan(),
            (Some(_), _) => true,
            (None, _) => {
                self.typed.try_insert((id, key), present)?;
                false
            }
        };
        if duplicate {
            self.error(b"Map keys must be unique", self.start);
        } else {
            frame.key = Some(key);
            frame.pending = true;
            if colon { frame.explicit = false; }
            self.at += usize::from(colon);
            self.phase = Phase::Gap(if colon && !frame.flow { Gap::Compact(self.at) } else { Gap::Value });
        }
        Ok(())
    }

    // Both Y2 and the alias-aware bracket stack finish here. Only the
    // outer flow collection has a block parent whose indentation applies.
    fn complete(&mut self, node: Node) {
        self.phase = if matches!(node.value, Value::Array(_) | Value::Object(_))
            && self.frames.last().is_some_and(|f| !f.flow) {
            Phase::Layout(node, self.start, false)
        } else { Phase::Parsed(node) };
    }

    #[inline(never)]
    fn layout(&mut self, node: Node, mut pos: usize, mut leading: bool, input: &[u8], doc: &mut Doc<'_>) -> Read<()> {
        let indent = self.frames.last().ok_or(MemError::Overflow)?.indent;
        for _ in 0..BYTE_CHUNK {
            if pos == self.at {
                if self.frames.last().is_some_and(|f| f.explicit && !f.pending) {
                    if let Some(binding) = self.binding.take() {
                        self.anchors.finish(binding, node, doc.meter)?;
                    }
                    self.phase = Phase::KeyText(KeyText::new(self.start, doc));
                } else { self.phase = Phase::Parsed(node); }
                return Ok(());
            }
            match input.get(pos).ok_or(MemError::Overflow)? {
                b'\n' | b'\r' => { self.line = pos + 1; leading = true; self.tab = None; }
                b' ' => {}
                b'\t' if leading => { self.tab.get_or_insert(pos); }
                b'#' => { leading = false; self.tab = None; }
                _ if leading => {
                    let column = self.tab.unwrap_or(pos).saturating_sub(self.line);
                    if column < indent || (column == indent && pos + 1 != self.at) {
                        let msg: &[u8] = if matches!(node.value, Value::Array(_)) {
                            b"Flow sequence in block collection must be sufficiently indented and end with a ]"
                        } else { b"Flow map in block collection must be sufficiently indented and end with a }" };
                        self.error(msg, pos);
                        return Ok(());
                    }
                    self.tab = None;
                    leading = false;
                }
                _ => {}
            }
            pos += 1;
        }
        self.phase = Phase::Layout(node, pos, leading);
        Ok(())
    }

    #[inline(never)]
    fn parsed(&mut self, node: Node, input: &[u8], doc: &mut Doc<'_>) -> Read<()> {
        let flow = self.frames.last().is_some_and(|f| f.flow);
        for _ in 0..BYTE_CHUNK {
            match input.get(self.at) {
                Some(b' ' | b'\t') => self.at += 1,
                Some(b':') if !flow && !input.get(self.at + 1).is_none_or(u8::is_ascii_whitespace) => {
                    let tail = input.get(self.at..).unwrap_or_default();
                    let len = tail.iter().take(80).take_while(|b| !b.is_ascii_whitespace()).count();
                    if self.frames.last().is_some_and(|f| !f.list() && !f.pending) {
                        self.span(IMPLICIT, self.start, input.get(self.start..self.at).unwrap_or_default());
                    } else {
                        self.span(b"Unexpected scalar at node end", self.at, tail.get(..len).unwrap_or_default());
                    }
                    break;
                }
                Some(b':') => {
                    if let Some((at, width)) = self.compact.filter(|_| !flow) {
                        // After a flow collection the colon introduces an empty sibling key.
                        if matches!(input.get(self.start), Some(b'[' | b'{')) {
                            self.attach(node, doc)?;
                            self.start = self.at;
                            return self.key(Value::Null, true, doc);
                        }
                        self.nested(at, width);
                        break;
                    }
                    return self.key(node.value, true, doc);
                }
                _ => {
                    if let Some(map) = self.frames.last().filter(|f| !f.list() && !f.pending) {
                        if map.flow || map.explicit { return self.key(node.value, false, doc); }
                        self.span(IMPLICIT, self.start, input.get(self.start..self.at).unwrap_or_default());
                    } else {
                        self.attach(node, doc)?;
                        self.after();
                    }
                    break;
                }
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn name(&mut self, input: &[u8], alias: bool, mut units: u64, doc: &mut Doc<'_>) -> Read<()> {
        let limit = self.at.saturating_add(BYTE_CHUNK);
        while self.at < limit {
            let rest = input.get(self.at..).ok_or(MemError::Overflow)?;
            if rest.first().is_none_or(|b| b.is_ascii_whitespace() || b"[]{},".contains(b)) {
                let bytes = input.get(self.start + 1..self.at).ok_or(MemError::Overflow)?;
                if bytes.is_empty() {
                    self.error(b"Anchor or alias name must not be empty", self.start);
                    return Ok(());
                }
                doc.meter.string(units)?;
                doc.meter.charge(bytes.len() as u64 * 2)?;
                let name = doc.values.try_text(bytes, u32::try_from(units).map_err(|_| MemError::Overflow)?)?;
                self.phase = if alias { Phase::Resolve(name) } else {
                    self.anchor = self.start;
                    self.binding = Some(self.anchors.begin(name, doc.meter)?);
                    Phase::Gap(Gap::Value)
                };
                return Ok(());
            }
            let (cp, n) = next_utf8_recovery(rest);
            self.at += n;
            units += 1 + u64::from(cp > 0xffff);
        }
        self.phase = Phase::Name(alias, units);
        Ok(())
    }

    // Y2 returns a bare Value. In documents with references we need each
    // edge for Y8's expanded weight, so keep the brackets on our own stack
    // and let Y2 decode each scalar. Other documents go straight to Flow.
    #[inline(never)]
    fn probe(&mut self, input: &[u8], doc: &mut Doc<'_>) -> Read<()> {
        let end = self.at.saturating_add(BYTE_CHUNK).min(input.len());
        let chunk = input.get(self.at..end).ok_or(MemError::Overflow)?;
        self.links = chunk.iter().any(|b| matches!(b, b'&' | b'*'));
        self.at = end;
        if self.links || end == input.len() {
            if doc.options.flags.slurp {
                doc.meter.depth(1)?;
                self.stream = Some(doc.values.try_array()?);
            }
            self.at = usize::from(input.starts_with(b"\xef\xbb\xbf")) * 3;
            self.line = self.at;
            self.phase = Phase::Gap(Gap::Line);
        }
        Ok(())
    }

    // A tag may precede an anchored collection. Keep such brackets visible
    // to the frame stack and leave scalar tag resolution to Y2.
    #[inline(never)]
    fn tag(&mut self, input: &[u8], mut space: bool, doc: &Doc<'_>) {
        for _ in 0..BYTE_CHUNK {
            let next = input.get(self.at);
            match next {
                Some(b' ' | b'\t') => space = true,
                Some(b'-' | b'?' | b':') if space && input.get(self.at + 1).is_none_or(u8::is_ascii_whitespace) =>
                    { self.phase = Phase::Gap(Gap::Value); return; }
                Some(b'[' | b'{' | b'&' | b'*' | b'!' | b'|' | b'>') if space || matches!(next, Some(b'[' | b'{')) => {
                    self.phase = Phase::Gap(Gap::Value);
                    return;
                }
                Some(_) if !space && !matches!(next, Some(b',' | b']' | b'}' | b'\r' | b'\n' | b'[' | b'{')) => {}
                _ => {
                    self.phase = if self.frames.last().is_some_and(|f| f.flow)
                        && !matches!(next, Some(b'\'' | b'"')) { Phase::Delimit }
                    else { Phase::Token(Flow::new(self.start, self.depth(), doc.values.budget()), input.len()) };
                    return;
                }
            }
            self.at += 1;
        }
        self.phase = Phase::Tag(space);
    }

    #[inline(never)]
    fn delimit(&mut self, input: &[u8], doc: &Doc<'_>) {
        for _ in 0..BYTE_CHUNK {
            match input.get(self.at) {
                None | Some(b',' | b']' | b'}' | b'\r' | b'\n') => {
                    let token = Flow::new(self.start, self.depth(), doc.values.budget());
                    self.phase = Phase::Token(token, self.at);
                    break;
                }
                _ => self.at += 1,
            }
        }
    }

    #[inline(never)]
    fn punctuation(&mut self, b: Option<u8>, gap: Gap, doc: &mut Doc<'_>) -> Read<bool> {
        let top = self.frames.last().ok_or(MemError::Overflow)?;
        let list = top.list();
        let close = if list { b']' } else { b'}' };
        if b.is_none() || (matches!(b, Some(b']' | b'}')) && b != Some(close)) {
            self.error(if list { b"Flow sequence must end with a ]" } else { b"Flow map must end with a }" }, self.at);
        } else if top.pending && (b == Some(close) || b == Some(b',')) {
            self.attach(Node::new(Value::Null), doc)?;
            self.after();
        } else if b == Some(close) {
            self.at += 1;
            self.close(doc)?;
        } else if b == Some(b',') && gap == Gap::Comma {
            self.at += 1;
            self.phase = Phase::Gap(Gap::Item);
        } else if gap == Gap::Comma || b == Some(b',') {
            self.error(b"Missing flow collection item or separator", self.at);
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    #[inline(never)]
    fn gap(&mut self, input: &[u8], gap: Gap, doc: &mut Doc<'_>) -> Read<()> {
        let Some(gap) = self.skip(input, gap) else { return Ok(()) };
        // Only an implicit block colon starts a compact value. Keep its first
        // property across tags and anchors, and the whitespace span for tabs.
        if let Gap::Compact(from) = gap {
            let start = if self.tab.take().is_some() { from } else { self.at };
            self.compact = Some((start, self.at - start));
        } else if gap == Gap::Line { self.compact = None; }
        let rest = input.get(self.at..).ok_or(MemError::Overflow)?;
        let b = rest.first().copied();
        let flow = self.frames.last().is_some_and(|f| f.flow);
        if flow {
            if self.punctuation(b, gap, doc)? { return Ok(()); }
        } else if gap == Gap::Line || rest.is_empty() {
            if !self.line(rest, doc)? { return Ok(()); }
        } else if gap == Gap::After {
            self.error(b"Unexpected token at node end", self.at);
            return Ok(());
        }
        self.start = self.at;
        let key = self.frames.last().is_some_and(|f| !f.list() && !f.pending && !f.explicit);
        match b {
            Some(b'-') if !flow && self.compact.is_some() && separated(rest, b"-") =>
                self.error(b"Unexpected block-seq-ind on same line with key", self.at),
            Some(b'?' | b':') if !flow && self.compact.is_some() && rest.get(1).is_none_or(u8::is_ascii_whitespace) => {
                let (at, width) = self.compact.filter(|_| gap != Gap::Value).unwrap_or((self.at, 0));
                self.nested(at, width);
            }
            Some(b'-' | b'?') if !flow && rest.get(1).is_none_or(u8::is_ascii_whitespace) => {
                if self.frames.last().is_some_and(|f| f.explicit && !f.pending) {
                    self.error(b"Expected a scalar key", self.at);
                    return Ok(());
                }
                let list = b == Some(b'-');
                if self.frames.last().is_none_or(|f| f.pending) { self.open(list, false, doc)?; }
                let frame = self.frames.last_mut().ok_or(MemError::Overflow)?;
                if list { frame.pending = true; } else { frame.explicit = true; }
                self.at += 1;
                self.phase = Phase::Gap(Gap::Value);
            }
            Some(b'|' | b'>' | b'[' | b'{') if key =>
                self.error(b"Expected a scalar key", self.at),
            Some(b'&' | b'*') => {
                self.phase = Phase::Name(b == Some(b'*'), 0);
                self.at += 1;
            }
            Some(b'!') if self.links || self.compact.is_some() => self.phase = Phase::Tag(false),
            Some(b'[' | b'{') if self.links => {
                self.open(b == Some(b'['), true, doc)?;
                self.phase = Phase::Gap(Gap::Item);
                self.at += 1;
            }
            Some(b'|' | b'>') if !flow => {
                let len = rest.iter().take(4).take_while(|b| !b.is_ascii_whitespace()).count();
                if let Some(i) = rest.iter().take(len).position(|&b| b == b'#') {
                    self.span(COMMENT, self.at + i, rest.get(i..).unwrap_or_default());
                    return Ok(());
                }
                self.phase = Phase::Header(self.at + len);
                self.at += len;
            }
            _ if flow && !matches!(b, Some(b'\'' | b'"')) => self.phase = Phase::Delimit,
            _ => self.phase = Phase::Token(Flow::new(self.at, self.depth(), doc.values.budget()), input.len()),
        }
        Ok(())
    }

    #[inline(never)]
    fn header(&mut self, input: &[u8], end: usize, doc: &mut Doc<'_>) -> Read<()> {
        for _ in 0..BYTE_CHUNK {
            match input.get(self.at) {
                Some(b' ' | b'\t') => {}
                Some(b'#') => self.comment = true,
                None | Some(b'\r' | b'\n') => {
                    if input.get(self.at) == Some(&b'\r') { self.at += 1; }
                    if input.get(self.at) == Some(&b'\n') { self.at += 1; }
                    self.comment = false;
                    let parent = self.frames.last().map_or(0, |f| f.indent);
                    let token = input.get(self.start..end).ok_or(MemError::Overflow)?;
                    if let Some(block) = Block::new(token, parent, self.at, doc.values.budget(), doc.meter)? {
                        self.phase = Phase::Block(block);
                    } else {
                        self.error(b"Invalid block scalar header", self.start);
                    }
                    break;
                }
                Some(_) if self.comment => {}
                _ => {
                    self.error(b"Unexpected token in block scalar header", self.at);
                    break;
                }
            }
            self.at += 1;
        }
        Ok(())
    }

    #[inline(never)]
    fn block(&mut self, input: &[u8], doc: &mut Doc<'_>, tick: impl FnMut() -> bool) -> Read<()> {
        let Phase::Block(ref mut block) = self.phase else { return Err(MemError::Overflow.into()) };
        if let Some((at, bytes, units)) = block.poll(input, doc.meter, tick)? {
            doc.meter.charge(bytes.len() as u64 * 2)?;
            let id = doc.values.try_text(bytes, units)?;
            if self.frames.last().is_some_and(|f| f.explicit && !f.pending) {
                self.key(Value::Text(id), false, doc)?;
                if matches!(self.phase, Phase::Error(..)) { return Ok(()); }
            } else { self.attach(Node::new(Value::Text(id)), doc)?; }
            self.line = at;
            self.at = at;
            self.phase = Phase::Gap(Gap::Line);
        }
        Ok(())
    }

    #[inline(never)]
    fn flow(token: &mut Flow, input: &[u8], end: usize, doc: &mut Doc<'_>,
        mut pause: impl FnMut() -> bool) -> Read<Option<(Value, usize)>> {
        let mut spent = false;
        if end < input.len() {
            // A delimited scalar belongs to the outer collection cursor.
            return token.poll(input.get(..end).ok_or(MemError::Overflow)?, doc,
                || core::mem::replace(&mut spent, true));
        }
        // Flow owns the complete subtree. Its first tick was already paid by
        // the enclosing loop. Charge subsequent steps inside Flow::poll.
        let mut left = 64;
        token.poll(input, doc, || {
            if left == 0 { return true; }
            left -= 1;
            core::mem::replace(&mut spent, true) && pause()
        })
    }

    /// Poll against the same input and invocation arena. One fuel tick admits
    /// one cursor step, even when the delegate checks fuel before starting.
    #[inline(never)]
    pub(crate) fn poll(&mut self, input: &[u8], doc: &mut Doc<'_>,
        mut should_yield: impl FnMut() -> bool) -> Read<Option<Value>> {
        for _ in 0..BYTE_CHUNK {
            if should_yield() { break; }
            doc.meter.charge(1)?;
            let mut spent = false;
            let tick = || core::mem::replace(&mut spent, true);
            match self.phase {
                Phase::Probe => self.probe(input, doc)?,
                Phase::Gap(gap) => self.gap(input, gap, doc)?,
                Phase::Name(alias, units) => self.name(input, alias, units, doc)?,
                // A malformed alias key fails before alias lookup or expansion.
                Phase::Resolve(name) => match input.get(self.at) {
                    Some(b' ' | b'\t') => self.at += 1,
                    Some(b':') if self.compact.is_some() && !self.frames.last().is_some_and(|f| f.flow) =>
                        self.parsed(Node::new(Value::Null), input, doc)?,
                    _ => self.phase = Phase::Alias(self.anchors.alias(name, self.depth(), doc.values, doc.meter)?),
                },
                Phase::Alias(ref mut alias) => {
                    if let Some(node) = alias.poll(doc.values, doc.meter, tick)? {
                        self.phase = Phase::Parsed(node);
                    }
                }
                Phase::Header(end) => self.header(input, end, doc)?,
                Phase::Block(_) => self.block(input, doc, tick)?,
                Phase::Tag(space) => self.tag(input, space, doc),
                Phase::Delimit => self.delimit(input, doc),
                Phase::Token(ref mut token, end) => {
                    if let Some((value, at)) = Self::flow(token, input, end, doc, &mut should_yield)? {
                        self.at = at;
                        self.complete(Node::new(value));
                    }
                }
                Phase::KeyText(ref mut key) => {
                    if let Some(id) = key.poll(input.get(..self.at).ok_or(MemError::Overflow)?, doc)? {
                        self.phase = Phase::Parsed(Node::new(Value::Text(id)));
                    }
                }
                Phase::Layout(node, pos, leading) => self.layout(node, pos, leading, input, doc)?,
                Phase::Parsed(node) => self.parsed(node, input, doc)?,
                Phase::Error(ref mut problem, width) => match problem.step(input, doc) {
                    // A tab already counts as content in the excerpt.
                    Err(QueryFail::Parse(mut msg)) if self.tab.is_some() => {
                        let first = msg.as_slice().iter().position(|&b| b == b'\n').ok_or(MemError::Overflow)? + 2;
                        let tail = msg.as_slice().get(first..).ok_or(MemError::Overflow)?;
                        let skip = tail.iter().position(|&b| b == b'\n').ok_or(MemError::Overflow)? + 1;
                        msg.as_mut_slice().copy_within(first + skip.., first);
                        msg.truncate(msg.len() - skip);
                        return Err(QueryFail::Parse(msg));
                    }
                    // Y2 exposes point diagnostics. Extend the underline for a block token.
                    Err(QueryFail::Parse(mut msg)) if width > 1 => {
                        doc.meter.string((msg.len() + width - 1) as u64)?;
                        msg.pop();
                        for _ in 1..width { msg.try_push(b'^')?; }
                        msg.try_push(b'\n')?;
                        return Err(QueryFail::Parse(msg));
                    }
                    result => result?,
                },
                Phase::Done => return Ok(Some(self.root.unwrap_or(Value::Null))),
            }
        }
        Ok(None)
    }
}

/// Y1 synchronous entry. Command frames pass their resolved caps to YamlReader
/// for the cycle diagnostic. Meter enforces the invocation limits in both paths.
pub(crate) fn read(input: &[u8], doc: &mut Doc<'_>) -> Read<Value> {
    let caps = Caps::of_limits(&crate::limits::Resolved::of_profile(0));
    let mut reader = YamlReader::new(doc, caps);
    loop {
        if let Some(root) = reader.poll(input, doc, || false)? { return Ok(root); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::y_format::{Csv, Scan, Scanner};
    use crate::cmd::jq_core::{JsonMode, Meter, Next, Reader, Style, Values, Writer};
    use crate::fiber::Fail;
    use crate::limits::Resolved;
    use crate::mem::{Budget, KChunks, LimitId};

    type Check<T = ()> = Result<T, &'static str>;

    fn session(slurp: bool, run: impl FnOnce(&mut Doc<'_>, Caps) -> Check) -> Check {
        crate::mem::testing::reset(1 << 30);
        let budget = Budget::root(LimitId(42), 1 << 40).map_err(|_| "budget")?;
        let limits = Resolved::of_profile(0);
        let caps = Caps::of_limits(&limits);
        let mut meter = Meter::new(caps, &budget);
        let Ok(Scan::Ready(mut options)) = Scanner::default().poll(&[], &mut meter, || false)
            else { return Err("options") };
        options.flags.slurp = slurp;
        let mut values = Values::new_in(&budget);
        let mut csv = Csv::new(&limits);
        run(&mut Doc { options: &options, values: &mut values, meter: &mut meter, csv: &mut csv }, caps)
    }

    fn parse(src: &[u8], doc: &mut Doc<'_>, caps: Caps) -> Read<Value> {
        let mut reader = YamlReader::new(doc, caps);
        for _ in 0..src.len() * 16 + 8192 {
            let mut spent = false;
            if let Some(value) = reader.poll(src, doc, || core::mem::replace(&mut spent, true))? {
                return Ok(value);
            }
        }
        Err(MemError::Overflow.into())
    }

    fn json(v: Value, doc: &mut Doc<'_>) -> Read<Vec<u8>> {
        let mut writer = Writer::new(Style { compact: true, ..Style::default() }, doc.values.budget());
        let mut out = KChunks::new_in(doc.values.budget());
        while let Next::Item(()) = writer.poll(v, doc.values, doc.meter, &mut out)? {}
        Ok(out.chunks().flatten().copied().collect())
    }

    fn field(doc: &mut Doc<'_>, step: Value, name: &[u8]) -> Check<Value> {
        let Value::Object(id) = step else { return Err("fixture object") };
        let key = doc.values.try_text(name, name.len() as u32).map_err(|_| "field")?;
        doc.values.object_get(id, key).ok_or("missing fixture field")
    }

    fn steps(doc: &mut Doc<'_>, src: &[u8]) -> Check<Vec<Value>> {
        let mut r = Reader::new(src, JsonMode::Single, doc.values.budget()).map_err(|_| "reader")?;
        let Ok(Next::Item(root)) = r.next(doc.values, doc.meter) else { return Err("fixture JSON") };
        let Value::Array(id) = field(doc, root, b"steps")? else { return Err("steps") };
        Ok(doc.values.array(id).to_vec())
    }

    fn replay(input: &[u8], expected: &[u8]) -> Check {
        session(false, |doc, caps| {
            let cases = steps(doc, input)?;
            let snapshots = steps(doc, expected)?;
            if cases.len() != snapshots.len() { return Err("step count"); }
            for (step, snap) in cases.into_iter().zip(snapshots) {
                let Value::Text(id) = field(doc, step, b"stdin")? else { return Err("stdin") };
                let src = doc.values.text(id).to_vec();
                let (code, out, err) = match parse(&src, doc, caps) {
                    Ok(value) => (0., json(value, doc).map_err(|_| "render")?, vec![]),
                    Err(QueryFail::Parse(msg)) => (5., vec![],
                        [b"yq: parse error: ".as_slice(), msg.as_slice(), b"\n"].concat()),
                    _ => return Err("unexpected terminal failure"),
                };
                if field(doc, snap, b"exitCode")? != Value::Num(code) { return Err("status"); }
                for (key, got) in [(b"stdout", out), (b"stderr", err)] {
                    let Value::Text(id) = field(doc, snap, key)? else { return Err("snapshot text") };
                    if doc.values.text(id) != got { return Err("snapshot bytes"); }
                }
            }
            Ok(())
        })
    }

    macro_rules! recorded {
        ($name:ident, $file:literal) => {
            #[test]
            fn $name() -> Check {
                replay(include_bytes!(concat!("../../../../test/cases/", $file, ".case.json")),
                    include_bytes!(concat!("../../../../test/cases/", $file, ".snap.json")))
            }
        };
    }
    recorded!(compact, "l15b1-s3/compact");
    recorded!(block, "l15b1-s3/05-block");
    recorded!(anchors, "l15b1-s3/06-anchors");
    recorded!(question_keys, "l15b1-s3/question-keys");
    recorded!(multiline_flow, "l15b1-s3/multiline-flow");
    recorded!(layout, "l15b1-s3/layout");
    recorded!(key_links, "l15b1-s3/key-links");
    recorded!(scalars, "l15b1-s2/03-scalars");
    recorded!(flow, "l15b1-s2/04-flow");
    recorded!(strings, "l15b1-s8/14-block-strings");

    fn check(src: &[u8], expected: &[u8], doc: &mut Doc<'_>, caps: Caps) -> Check {
        let root = parse(src, doc, caps).map_err(|_| "parse")?;
        if json(root, doc).map_err(|_| "json")? != expected { return Err("JSON bytes"); }
        Ok(())
    }

    #[test]
    fn binary_comments_and_long_anchors() -> Check {
        session(false, |doc, caps| {
            check(b"p: \"\\0\xff\"\r\n# eof", "{\"p\":\"\\u0000ÿ\"}\n".as_bytes(), doc, caps)?;
            if !matches!(read(b"k: 'word'#bad", doc), Err(QueryFail::Parse(_))) { return Err("comment"); }
            let name = vec![b'z'; BYTE_CHUNK * 4];
            let long = [b"a: &".as_slice(), &name, b" 1\nb: *", &name].concat();
            check(&long, b"{\"a\":1,\"b\":1}\n", doc, caps)
        })
    }

    #[test]
    fn stream_markers_and_document_local_anchors() -> Check {
        session(true, |doc, caps| {
            check(b"# only", b"[]\n", doc, caps)?;
            check(b"---\n# empty", b"[null]\n", doc, caps)?;
            check(b"---\nx: 1\n---\nx: 2\n", b"[{\"x\":1},{\"x\":2}]\n", doc, caps)?;
            check(b"---\nx: '---'\n...\n---\nk: |-\n  ---\n",
                b"[{\"x\":\"---\"},{\"k\":\"---\"}]\n", doc, caps)?;
            if !matches!(read(b"a: &x 1\n---\nb: *x", doc), Err(QueryFail::Parse(_))) {
                return Err("anchor escaped document");
            }
            Ok(())
        })
    }

    fn limit(src: &[u8], doc: &mut Doc<'_>, caps: Caps, expected: &'static str) -> Check {
        *doc.meter = Meter::new(caps, doc.values.budget());
        if matches!(parse(src, doc, caps), Err(QueryFail::Fail(Fail::CmdLimit { limit, .. }))
            if limit == expected) { Ok(()) } else { Err(expected) }
    }

    #[test]
    fn expanded_weights_and_cycles() -> Check {
        session(false, |doc, base| {
            // Three root slots plus 2 + 6 + 14 descendants.
            let src = b"a: &a [1, 2]\nb: &b [*a, *a]\nc: [*b, *b]";
            let caps = Caps { elements: 25, depth: 4, array: 2, ..base };
            *doc.meter = Meter::new(caps, doc.values.budget());
            parse(src, doc, caps).map_err(|_| "exact alias cost")?;
            limit(src, doc, Caps { elements: 24, ..caps }, "maxQueryElements")?;
            limit(src, doc, Caps { depth: 3, ..caps }, "maxQueryDepth")?;
            limit(src, doc, Caps { array: 1, ..caps }, "maxArrayElements")?;
            for cycle in [b"a: &x [*x]".as_slice(), b"a: &x\n  b: *x", b"&x {k: [*x]}", b"x: &x !!seq [*x]"] {
                limit(cycle, doc, caps, "maxQueryElements")?;
            }
            let mut doubled = b"start: &a []".to_vec();
            for key in b'b'..=b'z' {
                let prev = key - 1;
                doubled.extend_from_slice(&[b'\n', key, b':', b' ', b'&', key, b' ',
                    b'[', b'*', prev, b',', b'*', prev, b']']);
            }
            limit(&doubled, doc, Caps { elements: 2048, ..base }, "maxQueryElements")
        })
    }

    #[test]
    fn cancellation_depth_and_output_limits() -> Check {
        session(false, |doc, caps| {
            let deep = b"- ".repeat(512);
            let mut reader = YamlReader::new(doc, caps);
            if !matches!(reader.poll(&deep, doc, || true), Ok(None)) || reader.at != 0 { return Err("cancel"); }
            if !matches!(reader.poll(&deep, doc, || false), Ok(None)) { return Err("poll bound"); }
            limit(&deep, doc, Caps { depth: 256, ..caps }, "maxQueryDepth")?;
            limit(b"? [x, y]\n: 1", doc, Caps { string: 7, ..caps }, "maxStringLength")?;
            limit(b"a: abc", doc, Caps { work: 0, ..caps }, "maxWorkUnits")?;
            limit(b"a: |-\n  abc", doc, Caps { string: 2, ..caps }, "maxStringLength")?;
            let src = [b"a: &x ".as_slice(), &vec![b'x'; 8192], b"\nb: *x"].concat();
            *doc.meter = Meter::new(Caps { output: 16384, ..caps }, doc.values.budget());
            let root = read(&src, doc).map_err(|_| "long alias")?;
            if !matches!(json(root, doc), Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxOutputSize", .. }))) {
                return Err("expanded output");
            }
            Ok(())
        })
    }
}
