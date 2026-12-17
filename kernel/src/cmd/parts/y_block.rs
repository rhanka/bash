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
    /// Start with a scalar or empty container. Count each child as it is parsed.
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
                Ok(Alias(Resolution::Reuse(*node, node.members)))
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
                Ok(Alias(Resolution::Missing(name, 0, detail)))
            }
        }
    }
}

pub(crate) struct Alias(Resolution);

enum Resolution {
    Reuse(Node, u64),
    Missing(TextId, usize, KBytes),
}

impl Alias {
    /// Yield before exposing the shared value until its entire weight is reserved.
    pub(crate) fn poll(&mut self, values: &Values, meter: &mut Meter,
        mut should_yield: impl FnMut() -> bool) -> Result<Option<Node>, QueryFail> {
        for _ in 0..BYTE_CHUNK {
            if should_yield() { return Ok(None); }
            match &mut self.0 {
                Resolution::Reuse(node, 0) => return Ok(Some(*node)),
                Resolution::Reuse(_, remaining) => {
                    // Array lengths were checked on construction. Reuse adds no array slots.
                    meter.member(false, 0)?;
                    *remaining -= 1;
                }
                Resolution::Missing(name, at, detail) => {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::jq_core::{JsonMode, Next, Reader, Style, Writer};
    use crate::fiber::Fail;
    use crate::limits::Resolved;
    use crate::mem::{KChunks, LimitId};

    type Test<T = ()> = Result<T, &'static str>;

    fn setup() -> Test<(Budget, Caps)> {
        crate::mem::testing::reset(1 << 30);
        let budget = Budget::root(LimitId(40), 1 << 40).map_err(|_| "budget")?;
        Ok((budget, Caps::of_limits(&Resolved::of_profile(0))))
    }

    fn column(src: &[u8], name: &[u8], v: &mut Values, m: &mut Meter) -> Test<Vec<Vec<u8>>> {
        let mut reader = Reader::new(src, JsonMode::Single, v.budget()).map_err(|_| "reader")?;
        let Ok(Next::Item(Value::Object(root))) = reader.next(v, m) else { return Err("root") };
        let steps = v.try_text(b"steps", 5).map_err(|_| "steps")?;
        let field = v.try_text(name, name.len() as u32).map_err(|_| "field")?;
        let Some(Value::Array(id)) = v.object_get(root, steps) else { return Err("steps array") };
        v.array(id).iter().map(|step| {
            let Value::Object(obj) = step else { return Err("step") };
            let Some(Value::Text(t)) = v.object_get(*obj, field) else { return Err("field value") };
            Ok(v.text(t).to_vec())
        }).collect()
    }

    fn scalar(token: &[u8], input: &[u8], v: &mut Values, m: &mut Meter) -> Test<(usize, TextId)> {
        let mut block = Block::new(token, 0, 0, v.budget(), m).map_err(|_| "header")?.ok_or("token")?;
        for _ in 0..input.len() * 4 + 8 {
            if !matches!(block.poll(input, m, || true), Ok(None)) { return Err("zero fuel"); }
            if let Some((at, bytes, units)) = block.poll(input, m, || false).map_err(|_| "block")? {
                if u64::from(units) != support::utf8::utf16_len(bytes) { return Err("unit count"); }
                return Ok((at, v.try_text(bytes, units).map_err(|_| "intern")?));
            }
        }
        Err("stalled block")
    }

    #[test]
    fn recorded_block_strings() -> Test {
        let (b, caps) = setup()?;
        let mut v = Values::new_in(&b);
        let mut m = Meter::new(caps, &b);
        let inputs = column(include_bytes!("../../../../test/cases/l15b1-s8/14-block-strings.case.json"),
            b"stdin", &mut v, &mut m)?;
        let outputs = column(include_bytes!("../../../../test/cases/l15b1-s8/14-block-strings.snap.json"),
            b"stdout", &mut v, &mut m)?;
        if inputs.len() != 3 || outputs.len() != 3 { return Err("step count"); }
        for (input, expected) in inputs.iter().zip(outputs) {
            let obj = v.try_object().map_err(|_| "object")?;
            let mut anchors = Anchors::new(&b, caps);
            let mut rest = input.as_slice();
            while !rest.is_empty() {
                let lf = rest.iter().position(|&b| b == b'\n').ok_or("line")?;
                let (line, tail) = rest.split_at_checked(lf).ok_or("header line")?;
                rest = tail.strip_prefix(b"\n").ok_or("LF")?;
                let key = v.try_text(line.get(..1).ok_or("key")?, 1).map_err(|_| "key")?;
                let token = line.get(3..).ok_or("value")?;
                let value = if let Some(def) = token.strip_prefix(b"&") {
                    let mut words = def.split(|&b| b == b' ');
                    let name = words.next().ok_or("name")?;
                    let text = words.next().ok_or("text")?;
                    let id = v.try_text(name, name.len() as u32).map_err(|_| "anchor")?;
                    let binding = anchors.begin(id, &mut m).map_err(|_| "begin")?;
                    let value = Value::Text(v.try_text(text, text.len() as u32).map_err(|_| "text")?);
                    anchors.finish(binding, Node::new(value), &mut m).map_err(|_| "finish")?;
                    value
                } else if let Some(name) = token.strip_prefix(b"*") {
                    let id = v.try_text(name, name.len() as u32).map_err(|_| "alias")?;
                    let mut alias = anchors.alias(id, 1, &v, &mut m).map_err(|_| "lookup")?;
                    alias.poll(&v, &mut m, || false).map_err(|_| "reuse")?.ok_or("scalar alias")?.value
                } else {
                    let (at, id) = scalar(token, rest, &mut v, &mut m)?;
                    rest = rest.get(at..).ok_or("offset")?;
                    Value::Text(id)
                };
                m.member(false, v.object_len(obj)).map_err(|_| "member")?;
                v.try_set(obj, key, value).map_err(|_| "set")?;
            }
            let mut writer = Writer::new(Style { compact: true, ..Style::default() }, &b);
            let mut out = KChunks::new_in(&b);
            if !matches!(writer.poll(Value::Object(obj), &v, &mut m, &mut out), Ok(Next::End))
                || out.chunks().flatten().copied().ne(expected) { return Err("recorded JSON"); }
        }
        Ok(())
    }

    #[test]
    fn paragraphs_chomping_indentation_and_boundaries() -> Test {
        let (b, mut caps) = setup()?;
        let mut v = Values::new_in(&b);
        let mut m = Meter::new(caps, &b);
        for (token, body, want) in [
            ("|", "  first\n  second\n\n", "first\nsecond\n"),
            ("|+", "  first\n  second\n\n", "first\nsecond\n\n"),
            (">-", "  a\r\n  b\r\n\r\n  c\n    d\n  e\n", "a b\nc\n  d\ne"),
            ("|2-", "\n    extra\n  # literal\n", "\n  extra\n# literal"),
            (">", "", ""),
        ] {
            let input = [body, "next: value"].concat();
            let (end, id) = scalar(token.as_bytes(), input.as_bytes(), &mut v, &mut m)?;
            if end != body.len() || v.text(id) != want.as_bytes() { return Err("block boundary"); }
        }
        // One header charge and one scan. A cancelled poll consumes neither.
        let mut limited = Meter::new(Caps { work: 2, ..caps }, &b);
        let mut block = Block::new(b"|", 0, 0, &b, &mut limited).map_err(|_| "header")?.ok_or("style")?;
        let spaces = [b' '; BYTE_CHUNK + 1];
        if !matches!(block.poll(&spaces, &mut limited, || true), Ok(None))
            || !matches!(block.poll(&spaces, &mut limited, || false), Ok(None))
            || block.pos != BYTE_CHUNK || !matches!(block.poll(&spaces, &mut limited, || false),
                Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxWorkUnits", .. }))) { return Err("work"); }
        let large = ["a".repeat(BYTE_CHUNK - 1), "🙂".repeat(4096)].concat();
        let input = [" ".repeat(BYTE_CHUNK + 1), large.clone(), "\n".repeat(1024)].concat();
        caps.string = (BYTE_CHUNK - 1 + 8192) as u64;
        let (_, id) = scalar(b"|-", input.as_bytes(), &mut v, &mut Meter::new(caps, &b))?;
        if v.text(id) != large.as_bytes() { return Err("chunk boundary"); }
        let mut m = Meter::new(caps, &b);
        let mut block = Block::new(b"|", 0, 0, &b, &mut m).map_err(|_| "clip")?.ok_or("header")?;
        for _ in 0..2048 {
            match block.poll(input.as_bytes(), &mut m, || false) {
                Ok(None) => continue,
                Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxStringLength", .. })) => return Ok(()),
                _ => return Err("one excess LF"),
            }
        }
        Err("stalled at string cap")
    }

    #[test]
    fn missing_recursive_and_shadowed_names() -> Test {
        let (b, caps) = setup()?;
        let mut v = Values::new_in(&b);
        let mut m = Meter::new(caps, &b);
        let mut a = Anchors::new(&b, caps);
        let key = v.try_text(b"missing", 7).map_err(|_| "name")?;
        let mut missing = a.alias(key, 0, &v, &mut m).map_err(|_| "lookup")?;
        if !matches!(missing.poll(&v, &mut m, || false), Err(QueryFail::Parse(detail))
            if detail.as_slice() == b"Unresolved alias (the anchor must be set before the alias): missing") {
            return Err("unresolved alias detail");
        }
        let outer = a.begin(key, &mut m).map_err(|_| "outer")?;
        if !matches!(a.alias(key, 0, &v, &mut m),
            Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryElements", .. }))) { return Err("cycle"); }
        let inner = a.begin(key, &mut m).map_err(|_| "inner")?;
        a.finish(inner, Node::new(Value::Bool(true)), &mut m).map_err(|_| "inner value")?;
        a.finish(outer, Node::new(Value::Null), &mut m).map_err(|_| "outer value")?;
        let mut alias = a.alias(key, 0, &v, &mut m).map_err(|_| "shadow lookup")?;
        if !matches!(alias.poll(&v, &mut m, || false), Ok(Some(node)) if node.value == Value::Bool(true)) {
            return Err("latest definition");
        }
        Ok(())
    }

    #[test]
    fn doubled_aliases_charge_every_descendant_before_reuse() -> Test {
        let (b, mut caps) = setup()?;
        caps.elements = 4072; // Sum of 2^(level + 1) - 2 for levels 1 through 10.
        caps.depth = 10;
        let mut m = Meter::new(caps, &b);
        let mut v = Values::new_in(&b);
        let mut a = Anchors::new(&b, caps);
        let mut key = v.try_text(b"base", 4).map_err(|_| "base")?;
        let base = a.begin(key, &mut m).map_err(|_| "base binding")?;
        a.finish(base, Node::new(Value::Null), &mut m).map_err(|_| "base value")?;
        for level in 1..=10 {
            let next = v.try_text(&[b'a' + level], 1).map_err(|_| "name")?;
            let binding = a.begin(next, &mut m).map_err(|_| "binding")?;
            let id = v.try_array().map_err(|_| "array")?;
            let mut parent = Node::new(Value::Array(id));
            for len in 0..2 {
                let mut alias = a.alias(key, 1, &v, &mut m).map_err(|_| "depth at cap")?;
                if !matches!(alias.poll(&v, &mut m, || true), Ok(None)) { return Err("cancel"); }
                let mut ready = None;
                for _ in 0..1024 {
                    let mut spent = false;
                    ready = alias.poll(&v, &mut m, || core::mem::replace(&mut spent, true))
                        .map_err(|_| "alias at cap")?;
                    if ready.is_some() { break; }
                }
                let child = ready.ok_or("stalled alias")?;
                parent.member(child, len, &mut m).map_err(|_| "exact cap")?;
                v.try_push(id, child.value).map_err(|_| "child")?;
            }
            a.finish(binding, parent, &mut m).map_err(|_| "finish")?;
            key = next;
        }
        if !matches!(a.alias(key, 1, &v, &mut m),
            Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryDepth", .. }))) { return Err("depth"); }
        let mut alias = a.alias(key, 0, &v, &mut m).map_err(|_| "root")?;
        if !matches!(alias.poll(&v, &mut m, || false),
            Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryElements", .. }))) { return Err("weight"); }
        Ok(())
    }
}
