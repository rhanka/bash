//! YAML block scalars and per-document anchor bindings (L15b-1 §4.2).
use crate::cmd::jq_core::{Caps, Meter, QueryFail, TextId, Value, Values};
use crate::cmd::support;
use crate::fiber::BYTE_CHUNK;
use crate::mem::{Budget, KBytes, KMap, MemError};

/// The parent charges the slot containing this value. Only descendants count here.
#[derive(Clone, Copy)]
pub(crate) struct Node {
    pub value: Value,
    members: u64,
    depth: u64,
}

impl Node {
    pub(crate) fn new(value: Value) -> Self {
        let container = matches!(value, Value::Array(_) | Value::Object(_));
        Self { value, members: 0, depth: u64::from(container) }
    }

    /// Call before inserting a child into a fresh array or mapping, including an alias.
    pub(crate) fn member(&mut self, child: Self, len: usize, meter: &mut Meter) -> Result<(), QueryFail> {
        let depth = self.depth.max(child.depth.saturating_add(1));
        meter.depth(depth)?;
        meter.member(matches!(self.value, Value::Array(_)), len)?;
        self.depth = depth;
        self.members = self.members.saturating_add(1).saturating_add(child.members);
        Ok(())
    }
}

/// An anchor can be shadowed while its own value is still being parsed.
#[derive(Clone, Copy)]
pub(crate) struct Binding(TextId, u64);

pub(crate) struct Anchors {
    names: KMap<TextId, (u64, Option<Node>)>,
    serial: u64,
    limit: u64,
}

impl Anchors {
    pub(crate) fn new(budget: &Budget, caps: Caps) -> Self {
        Self { names: KMap::new_in(budget), serial: 0, limit: caps.elements }
    }

    /// Y3 interns the spelling without '&' or '*' in the invocation arena.
    pub(crate) fn begin(&mut self, name: TextId, meter: &mut Meter) -> Result<Binding, QueryFail> {
        meter.charge(1)?;
        self.serial = self.serial.checked_add(1).ok_or(MemError::Overflow)?;
        self.names.try_insert(name, (self.serial, None))?;
        Ok(Binding(name, self.serial))
    }

    pub(crate) fn finish(&mut self, Binding(name, serial): Binding, node: Node,
        meter: &mut Meter) -> Result<(), QueryFail> {
        meter.charge(1)?;
        if let Some((current, slot)) = self.names.get_mut(&name) {
            if *current == serial { *slot = Some(node); }
        }
        Ok(())
    }

    pub(crate) fn alias(&self, name: TextId, parents: u64, values: &Values,
        meter: &mut Meter) -> Result<Alias, QueryFail> {
        meter.charge(1)?;
        match self.names.get(&name) {
            Some((_, Some(node))) => {
                meter.depth(parents.saturating_add(node.depth))?;
                Ok(Alias::Reuse(*node, node.members))
            }
            // A back edge to an unfinished value has infinite expanded weight.
            Some((_, None)) => Err(QueryFail::Fail(support::build_limit(values.budget(), b"yq",
                b"query input element", self.limit, false, "maxQueryElements", false))),
            None => {
                let prefix = b"Unresolved alias (the anchor must be set before the alias): ";
                meter.string(prefix.len() as u64 + values.units(name) as u64)?;
                meter.charge(prefix.len() as u64)?;
                let mut detail = KBytes::new_in(values.budget());
                detail.try_extend_from_slice(prefix)?;
                Ok(Alias::Missing(name, 0, detail))
            }
        }
    }
}

pub(crate) enum Alias {
    Reuse(Node, u64),
    Missing(TextId, usize, KBytes),
}

impl Alias {
    /// Yield before exposing the shared value until its entire weight is reserved.
    pub(crate) fn poll(&mut self, values: &Values, meter: &mut Meter,
        mut should_yield: impl FnMut() -> bool) -> Result<Option<Node>, QueryFail> {
        for _ in 0..BYTE_CHUNK {
            if should_yield() { return Ok(None); }
            match self {
                Self::Reuse(node, 0) => return Ok(Some(*node)),
                Self::Reuse(_, remaining) => {
                    // Array lengths were checked on construction. Reuse adds no array slots.
                    meter.member(false, 0)?;
                    *remaining -= 1;
                }
                Self::Missing(name, at, detail) => {
                    let text = values.text(*name);
                    let end = at.saturating_add(BYTE_CHUNK).min(text.len());
                    if let Some(bytes) = text.get(*at..end) {
                        meter.charge(bytes.len() as u64)?;
                        detail.try_extend_from_slice(bytes)?;
                    }
                    *at = end;
                    if end == text.len() {
                        let empty = KBytes::new_in(values.budget());
                        return Err(QueryFail::Parse(core::mem::replace(detail, empty)));
                    }
                    return Ok(None);
                }
            }
        }
        Ok(None)
    }
}

/// The cursor starts at the first byte after the header line. Hold breaks until the
/// next nonblank line decides folding or chomping, even across a suspension.
pub(crate) struct Block {
    folded: bool,
    chomp: u8,
    parent: usize,
    indent: Option<usize>,
    line: usize,
    pos: usize,
    copying: bool,
    more: bool,
    space: bool,
    breaks: usize,
    end: Option<usize>,
    text: KBytes,
    units: u64,
}

impl Block {
    /// Y3 supplies the indicator token without any trailing comment or whitespace.
    pub(crate) fn new(token: &[u8], parent: usize, at: usize, budget: &Budget,
        meter: &mut Meter) -> Result<Option<Self>, QueryFail> {
        if token.len() > 3 { return Ok(None); }
        meter.charge(1)?;
        let Some((&style, flags)) = token.split_first() else { return Ok(None) };
        if !matches!(style, b'|' | b'>') { return Ok(None); }
        let mut chomp = 0;
        let mut indent = None;
        for &flag in flags {
            match flag {
                b'+' | b'-' if chomp == 0 => chomp = flag,
                b'1'..=b'9' if indent.is_none() => indent = Some(parent.saturating_add((flag - b'0') as usize)),
                _ => return Ok(None),
            }
        }
        Ok(Some(Self {
            folded: style == b'>', chomp, parent, indent, line: at, pos: at, copying: false,
            more: false, space: false, breaks: 0, end: None, text: KBytes::new_in(budget), units: 0,
        }))
    }

    fn finish(&mut self, at: usize, eof: bool) {
        self.end = Some(at);
        // At the document boundary yq trims terminal blank lines (14-block-strings).
        self.breaks = match self.chomp {
            b'-' => 0,
            b'+' if !eof => self.breaks,
            _ => usize::from(!self.text.is_empty()),
        };
    }

    fn start_line(&mut self, first: u8) {
        let indent = self.pos - self.line;
        if indent <= self.parent || self.indent.is_some_and(|n| indent < n) {
            self.finish(self.line, false);
            return;
        }
        self.indent = Some(indent);
        let more = matches!(first, b' ' | b'\t');
        if self.folded && !self.text.is_empty() && !self.more && !more && self.breaks > 0 {
            if self.breaks == 1 {
                self.space = true;
            } else {
                self.breaks -= 1;
            }
        }
        self.more = more;
        self.copying = true;
    }

    fn append(&mut self, bytes: &[u8], meter: &mut Meter) -> Result<(), QueryFail> {
        meter.charge(bytes.len() as u64)?;
        self.units += support::utf8::utf16_len(bytes);
        meter.string(self.units)?;
        self.text.try_extend_from_slice(bytes)?;
        Ok(())
    }

    /// Return the next unconsumed line offset and the bytes and UTF-16 length for
    /// Values::try_text. The caller owns interning. Each poll handles one bounded piece.
    pub(crate) fn poll(&mut self, input: &[u8], meter: &mut Meter,
        mut should_yield: impl FnMut() -> bool) -> Result<Option<(usize, &[u8], u32)>, QueryFail> {
        if should_yield() { return Ok(None); }
        meter.charge(1)?;
        if self.copying || self.end.is_some() {
            if self.breaks > 0 {
                let n = self.breaks.min(BYTE_CHUNK);
                let fill = if self.space { b' ' } else { b'\n' };
                self.append([fill; BYTE_CHUNK].get(..n).unwrap_or_default(), meter)?;
                self.breaks -= n;
                self.space = false;
                return Ok(None);
            }
            if let Some(at) = self.end {
                let units = u32::try_from(self.units).map_err(|_| MemError::Overflow)?;
                return Ok(Some((at, &self.text, units)));
            }
        }
        let start = self.pos;
        while self.pos - start < BYTE_CHUNK {
            let Some(&b) = input.get(self.pos) else {
                if self.copying { self.append(input.get(start..self.pos).unwrap_or_default(), meter)?; }
                self.finish(self.pos, true);
                return Ok(None);
            };
            if matches!(b, b'\r' | b'\n') {
                if self.copying { self.append(input.get(start..self.pos).unwrap_or_default(), meter)?; }
                self.pos += 1;
                if b == b'\r' && input.get(self.pos) == Some(&b'\n') { self.pos += 1; }
                self.line = self.pos;
                self.breaks += 1;
                self.copying = false;
                return Ok(None);
            }
            if self.copying {
                let end = self.pos.saturating_add(4).min(input.len());
                let len = support::utf8::next_char_len(input.get(self.pos..end).unwrap_or_default());
                if self.pos - start + len > BYTE_CHUNK { break; }
                self.pos += len;
            } else if b == b' ' && self.indent != Some(self.pos - self.line) {
                self.pos += 1;
            } else {
                self.start_line(b);
                return Ok(None);
            }
        }
        if self.copying { self.append(input.get(start..self.pos).unwrap_or_default(), meter)?; }
        Ok(None)
    }
}
