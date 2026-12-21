//! L15b-2 X4. Bind document keys in the same arena as the X3 value scanner.
use super::y_format::Doc;
use super::y_toml_value::{Scan, Scanner, REDEFINED};
use crate::cmd::jq_core::{ObjectId, QueryFail, TextId, Value};
use crate::cmd::support;
use crate::mem::{Budget, KBytes, KMap, KVec, MemError};

type Result<T> = core::result::Result<T, QueryFail>;

#[derive(Clone, Copy)]
struct Table {
    id: ObjectId,
    depth: u64,
}

// Only tables created by the document reader can be extended. In particular,
// inline objects and dates look like objects in the arena but remain sealed.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Implicit,
    Dotted,
    Explicit,
    Element,
}

struct Tables(KMap<ObjectId, Kind>);

impl Tables {
    fn create(&mut self, kind: Kind, doc: &mut Doc<'_>) -> Result<ObjectId> {
        let id = doc.values.try_object()?;
        self.0.try_insert(id, kind)?;
        Ok(id)
    }

    // A header traverses the newest element of every enclosing array of
    // tables. A literal array, even one containing objects, cannot be extended.
    fn descend(&mut self, parent: Table, key: TextId, kind: Kind, doc: &mut Doc<'_>)
        -> Result<Option<Table>> {
        use Kind::*;
        doc.meter.charge(1)?;
        let prev = doc.values.object_get(parent.id, key);
        let mut depth = parent.depth.checked_add(1).ok_or(MemError::Overflow)?;
        doc.meter.depth(depth)?;
        if kind == Element || matches!(prev, Some(Value::Array(_))) {
            if !matches!(kind, Implicit | Element) { return Ok(None); }
            depth = depth.checked_add(1).ok_or(MemError::Overflow)?;
            doc.meter.depth(depth)?;
            let array = match prev {
                None => {
                    doc.meter.member(false, doc.values.object_len(parent.id))?;
                    let a = doc.values.try_array()?;
                    doc.values.try_set(parent.id, key, Value::Array(a))?;
                    a
                }
                Some(Value::Array(a)) => {
                    let Some(&Value::Object(id)) = doc.values.array(a).last() else { return Ok(None) };
                    if self.0.get(&id) != Some(&Element) { return Ok(None); }
                    if kind == Implicit { return Ok(Some(Table { id, depth })); }
                    a
                }
                _ => return Ok(None),
            };
            doc.meter.member(true, doc.values.array(array).len())?;
            let id = self.create(Element, doc)?;
            doc.values.try_push(array, Value::Object(id))?;
            return Ok(Some(Table { id, depth }));
        }
        let id = match prev {
            None => {
                doc.meter.member(false, doc.values.object_len(parent.id))?;
                let child = self.create(kind, doc)?;
                doc.values.try_set(parent.id, key, Value::Object(child))?;
                child
            }
            Some(Value::Object(child)) => {
                match (self.0.get(&child), kind) {
                    (Some(Implicit), Explicit) => { self.0.try_insert(child, Explicit)?; }
                    (Some(_), Implicit) | (Some(Dotted), Dotted) => {}
                    _ => return Ok(None),
                }
                child
            }
            _ => return Ok(None),
        };
        Ok(Some(Table { id, depth }))
    }
}

// X3 supplies the error position. Locate and render its three-line excerpt
// incrementally so a long prefix, line or caret cannot monopolize a poll.
enum Phase { Locate, Label, Line, Caret }

struct Excerpt {
    pos: usize,
    at: usize,
    prev: usize,
    start: usize,
    line: u64,
    number: u64,
    width: usize,
    spaces: u64,
    phase: Phase,
    out: KBytes,
}

impl Excerpt {
    fn new(pos: usize, reason: &[u8], doc: &mut Doc<'_>) -> Result<Self> {
        let mut e = Self {
            pos, at: 0, prev: 0, start: 0, line: 1, number: 1, width: 0,
            spaces: 0, phase: Phase::Locate, out: KBytes::new_in(doc.values.budget()),
        };
        e.put(b"Invalid TOML document: ", doc)?;
        e.put(reason, doc)?;
        e.put(b"\n\n", doc)?;
        Ok(e)
    }

    fn put(&mut self, bytes: &[u8], doc: &mut Doc<'_>) -> Result<()> {
        doc.meter.string(self.out.len() as u64 + bytes.len() as u64)?;
        self.out.try_extend_from_slice(bytes)?;
        Ok(())
    }

    fn finish(&mut self, doc: &Doc<'_>) -> QueryFail {
        let blank = KBytes::new_in(doc.values.budget());
        QueryFail::Parse(core::mem::replace(&mut self.out, blank))
    }

    #[inline(never)]
    fn step(&mut self, src: &[u8], doc: &mut Doc<'_>) -> Result<()> {
        use Phase::*;
        let rest = src.get(self.at..).ok_or(MemError::Overflow)?;
        let empty = rest.is_empty() || rest.starts_with(b"\n") || rest.starts_with(b"\r\n");
        match self.phase {
            Locate if self.at < self.pos => {
                let prefix = src.get(self.at..self.pos).ok_or(MemError::Overflow)?;
                if prefix.first() == Some(&b'\n') {
                    self.at += 1;
                    self.prev = self.start;
                    self.start = self.at;
                    self.line += 1;
                    self.spaces = 0;
                } else {
                    let n = support::utf8::next_char_len(prefix.get(..4).unwrap_or(prefix));
                    self.spaces += if n == 4 { 2 } else { 1 };
                    self.at += n;
                }
            }
            Locate => {
                let prev = src.get(self.prev..self.start).ok_or(MemError::Overflow)?;
                let show = !matches!(prev, b"" | b"\n" | b"\r\n");
                self.at = if show { self.prev } else { self.start };
                self.number = self.line - u64::from(show);
                self.width = support::fmt_u64(self.line + 1, &mut [0; 20]).len();
                self.spaces += self.width as u64 + 3;
                self.phase = Label;
            }
            Label if self.number > self.line && empty => {
                return Err(self.finish(doc));
            }
            Label => {
                let mut buf = [0; 20];
                let digits = support::fmt_u64(self.number, &mut buf);
                self.put(digits, doc)?;
                if digits.len() < self.width { self.put(b" ", doc)?; }
                self.put(b":  ", doc)?;
                self.phase = Line;
            }
            Line if !empty => {
                self.put(rest.get(..1).ok_or(MemError::Overflow)?, doc)?;
                self.at += 1;
            }
            Line => {
                self.put(b"\n", doc)?;
                if self.number > self.line {
                    return Err(self.finish(doc));
                }
                self.at += if rest.starts_with(b"\r\n") { 2 } else { usize::from(!rest.is_empty()) };
                self.phase = if self.number == self.line { Caret } else { Label };
                self.number += 1;
            }
            Caret if self.spaces > 0 => {
                self.put(b" ", doc)?;
                self.spaces -= 1;
            }
            Caret => {
                self.put(b"^\n", doc)?;
                self.phase = Label;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Trim,
    Start,
    Comment,
    Key,
    Bare(usize),
    Separator,
    Walk(Table, usize),
    Rhs(Table, TextId),
    Token(Option<(ObjectId, TextId)>),
    End,
}

pub(crate) struct TomlReader {
    left: usize,
    right: usize,
    pos: usize,
    start: usize,
    mode: Mode,
    header: usize,
    root: Option<Table>,
    section: Option<Table>,
    path: KVec<TextId>,
    tables: Tables,
    scanner: Scanner,
    error: Option<Excerpt>,
}

impl TomlReader {
    pub(crate) fn new(budget: &Budget) -> Self {
        Self {
            left: 0, right: 0, pos: 0, start: 0, mode: Mode::Trim, header: 0,
            root: None, section: None, path: KVec::new_in(budget),
            tables: Tables(KMap::new_in(budget)), scanner: Scanner::new(0, 0, budget),
            error: None,
        }
    }

    fn bad(&mut self, pos: usize, reason: &[u8], doc: &mut Doc<'_>) -> Result<()> {
        self.error = Some(Excerpt::new(pos, reason, doc)?);
        Ok(())
    }

    fn key(&mut self, key: TextId, doc: &mut Doc<'_>) -> Result<()> {
        let depth = if self.header == 0 { self.section.ok_or(MemError::Overflow)?.depth } else { 1 };
        // The final key of an assignment can name a scalar at the current level.
        doc.meter.depth(depth + self.path.len() as u64 + u64::from(self.header != 0))?;
        self.path.try_push(key)?;
        self.mode = Mode::Separator;
        Ok(())
    }

    #[inline(never)]
    fn name(&mut self, src: &[u8], doc: &mut Doc<'_>) -> Result<()> {
        let rest = src.get(self.pos..).ok_or(MemError::Overflow)?;
        let c = rest.first().copied();
        let bare = c.is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
        if let Mode::Bare(from) = self.mode {
            if bare {
                self.pos += 1;
                return Ok(());
            }
            let bytes = src.get(from..self.pos).ok_or(MemError::Overflow)?;
            doc.meter.charge(bytes.len() as u64)?;
            doc.meter.string(bytes.len() as u64)?;
            let units = u32::try_from(bytes.len()).map_err(|_| MemError::Overflow)?;
            return self.key(doc.values.try_text(bytes, units)?, doc);
        }
        let Some(b) = c else {
            return self.bad(self.start, b"incomplete key-value: cannot find end of key", doc);
        };
        let end = if self.header == 0 { b'=' } else { b']' };
        match b {
            b' ' | b'\t' => self.pos += 1,
            _ if matches!(self.mode, Mode::Key) => {
                if bare {
                    self.mode = Mode::Bare(self.pos);
                } else if matches!(b, b'\'' | b'"') {
                    if rest.starts_with(&[b; 3]) {
                        return self.bad(self.pos,
                            b"illegal quoted key: multiline strings are not allowed", doc);
                    }
                    self.scanner = Scanner::new(self.pos, 0, doc.values.budget());
                    self.mode = Mode::Token(None);
                } else {
                    let reason: &[u8] = if b == end { b"unexpected end of key" }
                        else if b == b'.' { b"illegal empty bare key" }
                        else { b"illegal character in key" };
                    return self.bad(self.pos, reason, doc);
                }
            }
            b'.' => {
                self.pos += 1;
                self.mode = Mode::Key;
            }
            _ if b == end => {
                self.pos += 1;
                if self.header == 2 {
                    if src.get(self.pos) != Some(&b']') {
                        return self.bad(self.pos, b"expected end of table array declaration", doc);
                    }
                    self.pos += 1;
                }
                let base = if self.header == 0 { self.section } else { self.root };
                self.mode = Mode::Walk(base.ok_or(MemError::Overflow)?, 0);
            }
            _ => return self.bad(self.pos, b"illegal character in key", doc),
        }
        Ok(())
    }

    #[inline(never)]
    fn walk(&mut self, table: Table, i: usize, doc: &mut Doc<'_>) -> Result<()> {
        let key = *self.path.as_slice().get(i).ok_or(MemError::Overflow)?;
        let last = i + 1 == self.path.len();
        let kind = match (self.header, last) {
            (0, true) => {
                doc.meter.charge(1)?;
                if doc.values.object_get(table.id, key).is_some() {
                    return self.bad(self.start, REDEFINED, doc);
                }
                doc.meter.member(false, doc.values.object_len(table.id))?;
                self.mode = Mode::Rhs(table, key);
                return Ok(());
            }
            (0, false) => Kind::Dotted,
            (_, false) => Kind::Implicit,
            (1, true) => Kind::Explicit,
            _ => Kind::Element,
        };
        let Some(child) = self.tables.descend(table, key, kind, doc)? else {
            return self.bad(self.start, REDEFINED, doc);
        };
        if last {
            self.section = Some(child);
            self.mode = Mode::End;
        } else {
            self.mode = Mode::Walk(child, i + 1);
        }
        Ok(())
    }
}

impl TomlReader {
    #[inline(never)]
    fn token(&mut self, src: &[u8], target: Option<(ObjectId, TextId)>, doc: &mut Doc<'_>)
        -> Result<()> {
        // Limit X3 to one batch, even when the outer caller has unlimited fuel.
        let mut spent = false;
        match self.scanner.poll(src, doc, || core::mem::replace(&mut spent, true))? {
            Scan::Yield => {}
            Scan::Invalid(at, reason) => {
                if reason == b"invalid value" {
                    let first = src.get(self.pos);
                    if matches!(first, Some(b'"' | b'\'')) {
                        if at == src.len() { return self.bad(self.pos, b"unfinished string", doc); }
                        if src.get(at).is_some_and(u8::is_ascii_control) {
                            return self.bad(at, b"control characters are not allowed in strings", doc);
                        }
                    }
                    if at == src.len() {
                        match (first, src.last()) {
                            (Some(b'['), Some(b'[' | b',')) =>
                                return self.bad(self.pos, b"unfinished array", doc),
                            (Some(b'{'), Some(b'{' | b',')) =>
                                return self.bad(self.pos, b"unfinished table", doc),
                            _ => {}
                        }
                    }
                }
                return self.bad(at, reason, doc);
            }
            Scan::Ready(value, end) => {
                self.pos = end;
                if let Some((table, key)) = target {
                    doc.values.try_set(table, key, value)?;
                    self.mode = Mode::End;
                } else if let Value::Text(key) = value {
                    self.key(key, doc)?;
                } else {
                    return self.bad(end, b"illegal character in key", doc);
                }
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn layout(&mut self, src: &[u8], doc: &mut Doc<'_>) -> Result<Option<Value>> {
        let rest = src.get(self.pos..).ok_or(MemError::Overflow)?;
        let Some(&b) = rest.first() else {
            return Ok(Some(Value::Object(self.root.ok_or(MemError::Overflow)?.id)));
        };
        match b {
            b'\n' => {
                self.mode = Mode::Start;
                self.pos += 1;
            }
            b'#' => {
                self.mode = Mode::Comment;
                self.pos += 1;
            }
            b' ' | b'\t' => self.pos += 1,
            b'\r' if rest.starts_with(b"\r\n") => self.pos += 1,
            _ if matches!(self.mode, Mode::Comment) => self.pos += 1,
            _ if matches!(self.mode, Mode::End) => self.bad(self.pos,
                b"each key-value declaration must be followed by an end-of-line", doc)?,
            _ => {
                self.header = if rest.starts_with(b"[[") { 2 } else { usize::from(b == b'[') };
                self.pos += self.header;
                self.start = self.pos;
                self.path.clear();
                self.mode = Mode::Key;
            }
        }
        Ok(None)
    }

    /// Supply the same input and Doc on resume. Dropping the reader cancels
    /// parsing without publishing a partial root.
    #[inline(never)]
    pub(crate) fn poll(&mut self, input: &[u8], doc: &mut Doc<'_>,
        mut should_yield: impl FnMut() -> bool) -> Result<Option<Value>> {
        for _ in 0..32 {
            if should_yield() { break; }
            doc.meter.charge(1)?;
            for _ in 0..16 {
                let end = input.len().checked_sub(self.right).ok_or(MemError::Overflow)?;
                let src = input.get(self.left..end).ok_or(MemError::Overflow)?;
                if let Some(error) = &mut self.error {
                    error.step(src, doc)?;
                    continue;
                }
                match self.mode {
                    Mode::Trim => {
                        if src.is_empty() { return Ok(Some(Value::Null)); }
                        if src.first().is_some_and(u8::is_ascii_whitespace) { self.left += 1; }
                        else if src.starts_with(b"\xef\xbb\xbf") { self.left += 3; }
                        else if src.last().is_some_and(u8::is_ascii_whitespace) { self.right += 1; }
                        else {
                            doc.meter.depth(1)?;
                            self.root = Some(Table { id: doc.values.try_object()?, depth: 1 });
                            self.section = self.root;
                            self.mode = Mode::Start;
                        }
                    }
                    Mode::Key | Mode::Bare(_) | Mode::Separator => self.name(src, doc)?,
                    Mode::Walk(table, index) => self.walk(table, index, doc)?,
                    Mode::Rhs(table, key) => {
                        // Preserve the opening delimiter's position for incomplete tokens.
                        if matches!(src.get(self.pos), Some(b' ' | b'\t')) {
                            self.pos += 1;
                        } else {
                            self.scanner = Scanner::new(self.pos, table.depth, doc.values.budget());
                            self.mode = Mode::Token(Some((table.id, key)));
                        }
                    }
                    Mode::Token(target) => {
                        self.token(src, target, doc)?;
                        break;
                    }
                    Mode::Start | Mode::Comment | Mode::End => {
                        if let Some(root) = self.layout(src, doc)? { return Ok(Some(root)); }
                    }
                }
            }
        }
        Ok(None)
    }
}

pub(crate) fn read(input: &[u8], doc: &mut Doc<'_>) -> Result<Value> {
    let mut reader = TomlReader::new(doc.values.budget());
    loop {
        if let Some(root) = reader.poll(input, doc, || false)? { return Ok(root); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::y_format::{self, Csv, Read};
    use crate::cmd::jq_core::{Caps, JsonMode, Meter, Next, Reader, Style, Values, Writer};
    use crate::fiber::Fail;
    use crate::limits::Resolved;
    use crate::mem::{KChunks, LimitId};

    type Test<T = ()> = core::result::Result<T, &'static str>;

    fn run(test: impl FnOnce(&mut Doc<'_>) -> Test) -> Test {
        crate::mem::testing::reset(1 << 30);
        let budget = Budget::root(LimitId(40), 1 << 30).map_err(|_| "budget")?;
        let limits = Resolved::of_profile(0);
        let mut meter = Meter::new(Caps::of_limits(&limits), &budget);
        let mut scan = y_format::Scanner::default();
        let Ok(y_format::Scan::Ready(options)) = scan.poll(&[], &mut meter, || false)
            else { return Err("options") };
        test(&mut Doc { options: &options, values: &mut Values::new_in(&budget),
            meter: &mut meter, csv: &mut Csv::new(&limits) })
    }

    fn json(root: Value, doc: &mut Doc<'_>) -> Test<Vec<u8>> {
        let mut out = KChunks::new_in(doc.values.budget());
        let mut writer = Writer::new(Style { compact: true, ..Style::default() }, doc.values.budget());
        while let Next::Item(()) = writer.poll(root, doc.values, doc.meter, &mut out)
            .map_err(|_| "render")? {}
        Ok(out.chunks().flatten().copied().collect())
    }

    fn field(doc: &mut Doc<'_>, obj: Value, name: &[u8]) -> Test<Value> {
        let Value::Object(id) = obj else { return Err("fixture object") };
        let key = doc.values.try_text(name, name.len() as u32).map_err(|_| "key")?;
        doc.values.object_get(id, key).ok_or("missing field")
    }

    fn bytes(doc: &mut Doc<'_>, obj: Value, name: &[u8]) -> Test<Vec<u8>> {
        let Value::Text(id) = field(doc, obj, name)? else { return Err("fixture text") };
        Ok(doc.values.text(id).to_vec())
    }

    fn steps(src: &[u8], doc: &mut Doc<'_>) -> Test<Vec<Value>> {
        let mut reader = Reader::new(src, JsonMode::Single, doc.values.budget()).map_err(|_| "JSON")?;
        let Ok(Next::Item(root)) = reader.next(doc.values, doc.meter) else { return Err("fixture") };
        let Value::Array(a) = field(doc, root, b"steps")? else { return Err("steps") };
        Ok(doc.values.array(a).to_vec())
    }

    fn replay(input: &[u8], output: &[u8], count: usize) -> Test {
        run(|doc| {
            let inputs = steps(input, doc)?;
            let outputs = steps(output, doc)?;
            if inputs.len() != count || outputs.len() != count { return Err("step count"); }
            let decode: Read = read;
            for (step, snap) in inputs.into_iter().zip(outputs) {
                let src = bytes(doc, step, b"stdin")?;
                let (code, stdout, stderr) = match decode(&src, doc) {
                    Ok(root) => (0.0, json(root, doc)?, vec![]),
                    Err(QueryFail::Parse(detail)) =>
                        (5.0, vec![], [b"yq: parse error: ", detail.as_slice(), b"\n"].concat()),
                    Err(_) => return Err("unexpected limit"),
                };
                if field(doc, snap, b"exitCode")? != Value::Num(code)
                    || bytes(doc, snap, b"stdout")? != stdout || bytes(doc, snap, b"stderr")? != stderr {
                    return Err("TOML replay mismatch");
                }
            }
            Ok(())
        })
    }

    #[test]
    fn recorded_tables() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b2-s4/05-toml-tables.case.json"),
            include_bytes!("../../../../test/cases/l15b2-s4/05-toml-tables.snap.json"), 5)
    }

    #[test]
    fn recorded_values_in_documents() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b2-s3/04-toml-values.case.json"),
            include_bytes!("../../../../test/cases/l15b2-s3/04-toml-values.snap.json"), 6)
    }

    #[test]
    fn nested_sections() -> Test {
        run(|doc| {
            let src = b"# header\r\na.b=1\na . 'c.d'=2\n\"a\\u002eb\"=3\n[x.y.z]\n[x]\n[x.y]\nk='#' # tail\n\
                [[p]]\n[p.t]\nv=1\n[[p.q]]\n[[p.q]]\n[p.q.t]\n[[p]]\n[p.t]\nv=2";
            let root = read(src, doc).map_err(|_| "table selection")?;
            if json(root, doc)? != b"{\"a\":{\"b\":1,\"c.d\":2},\"a.b\":3,\"x\":{\"y\":{\"z\":{},\"k\":\"#\"}},\
                \"p\":[{\"t\":{\"v\":1},\"q\":[{},{\"t\":{}}]},{\"t\":{\"v\":2}}]}\n" {
                return Err("wrong table or key");
            }
            for bad in [b"x=1\nx.y=2".as_slice(), b"[x.y]\n[x]\ny.z=2", b"a.b=1\n[a]",
                b"[a]\n[[a]]", b"[[a]]\n[a]", b"x=[{}]\n[[x]]", b"x={}\n[x.y]",
                b"x=2024-01-02\nx.y=1", b"x.y=1\nx.y=2", b"x=1\nx=bad"] {
                if !matches!(read(bad, doc), Err(QueryFail::Parse(d))
                    if d.as_slice().starts_with(b"Invalid TOML document: trying to redefine")) {
                    return Err("duplicate accepted or misdiagnosed");
                }
            }
            Ok(())
        })
    }

    #[test]
    fn exact_limits_and_one_over() -> Test {
        run(|doc| {
            let c = Caps::of_limits(&Resolved::of_profile(0));
            for (src, exact, low, name) in [
                (b"[[p]]\nx.y=[]".as_slice(), Caps { depth: 5, ..c }, Caps { depth: 4, ..c }, "maxQueryDepth"),
                (b"[a.b]\n[a.c]", Caps { elements: 3, ..c }, Caps { elements: 2, ..c }, "maxQueryElements"),
                (b"[[p]]\n[[p]]", Caps { array: 2, ..c }, Caps { array: 1, ..c }, "maxArrayElements"),
                (b"ab=1", Caps { string: 2, ..c }, Caps { string: 1, ..c }, "maxStringLength"),
                (b"#", Caps { work: 1, ..c }, Caps { work: 0, ..c }, "maxWorkUnits"),
            ] {
                *doc.meter = Meter::new(exact, doc.values.budget());
                read(src, doc).map_err(|_| "exact cap")?;
                *doc.meter = Meter::new(low, doc.values.budget());
                if !matches!(read(src, doc), Err(QueryFail::Fail(Fail::CmdLimit { limit, .. }))
                    if limit == name) { return Err("wrong limit"); }
            }
            *doc.meter = Meter::new(Caps { depth: 8, ..c }, doc.values.budget());
            match read(&b"x.".repeat(8192), doc) {
                Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryDepth", .. })) => Ok(()),
                _ => Err("deep path"),
            }
        })
    }

    #[test]
    fn yield_and_cancel() -> Test {
        run(|doc| {
            let long = vec![b'a'; 4096];
            for tail in [b"'=1".as_slice(), b"'=bad"] {
                let src = [b"[[p]]\n'".as_slice(), &long, tail].concat();
                let mut reader = TomlReader::new(doc.values.budget());
                if !matches!(reader.poll(&src, doc, || false), Ok(None)) { return Err("poll bound"); }
                let pos = reader.pos;
                if !matches!(reader.poll(&src, doc, || true), Ok(None)) || reader.pos != pos {
                    return Err("cancellation");
                }
                let mut completed = false;
                for _ in 0..2048 {
                    let mut tick = false;
                    match reader.poll(&src, doc, || core::mem::replace(&mut tick, true)) {
                        Ok(None) => continue,
                        Ok(Some(v)) if tail == b"'=1" && json(v, doc)? ==
                            [b"{\"p\":[{\"".as_slice(), &long, b"\":1}]}\n"].concat() => { completed = true; break; }
                        Err(QueryFail::Parse(msg)) if tail == b"'=bad" && msg.as_slice().ends_with(b"^\n")
                            && msg.len() > 2 * long.len() => { completed = true; break; }
                        _ => return Err("resume"),
                    }
                }
                if !completed { return Err("stalled"); }
            }
            Ok(())
        })
    }

    #[test]
    fn multiline_key_diagnostics() -> Test {
        run(|doc| {
            for (src, caret) in [
                (b"\"\"\"a\"\"\"=1".as_slice(), b"    ^\n".as_slice()),
                (b"'''a'''=1", b"    ^\n"),
                (b"a.\"\"\"b\"\"\"=1", b"      ^\n"),
                (b"[[p.'''x''']]", b"        ^\n"),
            ] {
                let reason = b"Invalid TOML document: illegal quoted key: multiline strings are not allowed";
                let expected = [reason.as_slice(), b"\n\n1:  ", src, b"\n", caret].concat();
                if !matches!(read(src, doc), Err(QueryFail::Parse(d)) if d.as_slice() == expected) {
                    return Err("wrong multiline key diagnostic");
                }
            }
            Ok(())
        })
    }

    #[test]
    fn document_error_positions() -> Test {
        run(|doc| {
            for (src, detail) in [
                (b"  x = 'no\n".as_slice(), b"unfinished string\n\n1:  x = 'no\n        ^\n".as_slice()),
                (b"x = [1,", b"unfinished array\n\n1:  x = [1,\n        ^\n"),
                (b"x = {y=1,", b"unfinished table\n\n1:  x = {y=1,\n        ^\n"),
                (b"a=1\n#\n#\n#\n#\n#\n#\n#\na=2\nb=1",
                    b"trying to redefine an already defined table or value\n\n8 :  #\n9 :  a=2\n     ^\n10:  b=1\n"),
                ("\n\n\"λ😀\" = bad\n".as_bytes(),
                    "invalid value\n\n1:  \"λ😀\" = bad\n            ^\n".as_bytes()),
            ] {
                if !matches!(read(src, doc), Err(QueryFail::Parse(d))
                    if d.as_slice().strip_prefix(b"Invalid TOML document: ") == Some(detail)) {
                    return Err("wrong excerpt or caret");
                }
            }
            Ok(())
        })
    }
}
