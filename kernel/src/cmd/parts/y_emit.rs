//! L15b-1 §5.3. Stage one YAML result from the invocation's jq arena.
use super::y_format::Doc;
use crate::cmd::jq_core::{emit::{number, put}, value::scalar, walk::{Step, Walk},
    Meter, QueryFail, TextId, Value, Values};
use crate::fiber::BYTE_CHUNK;
use crate::mem::{KChunks, KString};

// Recognize scalar spellings without converting long digit strings to numbers.
#[derive(Default)]
enum Numeric {
    #[default]
    Start,
    Sign, Zero, Integer, Point, Decimal, Exp, ExpSign, Exponent,
    Hex(bool), Octal(bool), Other,
}

impl Numeric {
    fn take(&mut self, b: u8) {
        use Numeric::*;
        *self = match (&*self, b) {
            (Start, b'+' | b'-') => Sign,
            (Start, b'0') => Zero,
            (Start | Sign | Zero | Integer, b'0'..=b'9') => Integer,
            (Start | Sign, b'.') => Point,
            (Zero | Integer, b'.') | (Point | Decimal, b'0'..=b'9') => Decimal,
            (Zero | Integer | Decimal, b'e' | b'E') => Exp,
            (Exp, b'+' | b'-') => ExpSign,
            (Exp | ExpSign | Exponent, b'0'..=b'9') => Exponent,
            (Zero, b'x') => Hex(false),
            (Hex(_), _) if b.is_ascii_hexdigit() => Hex(true),
            (Zero, b'o') => Octal(false),
            (Octal(_), b'0'..=b'7') => Octal(true),
            _ => Other,
        };
    }

    fn complete(&self) -> bool {
        use Numeric::*;
        matches!(self, Zero | Integer | Decimal | Exponent | Hex(true) | Octal(true))
    }
}

#[derive(Default)]
struct Scan {
    at: usize,
    numeric: Numeric,
    quote: bool,
    marker: bool,
    single: bool,
    double: bool,
    control: bool,
    first_content: Option<u8>,
    content_end: usize,
    trim_end: usize,
    separator: bool,
    multiline: bool,
    columns: usize,
    widest: usize,
    word: usize,
    longest: usize,
    line_start: usize,
    keep: bool,
    extra: usize,
}

enum Style { Plain, Quoted, Single, Literal }

impl Scan {
    // Look across piece boundaries for mapping separators and comments.
    fn step(&mut self, bytes: &[u8], key: bool, root: bool, meter: &mut Meter)
        -> Result<Option<Style>, QueryFail>
    {
        let end = self.at.saturating_add(BYTE_CHUNK).min(bytes.len());
        meter.charge(end.saturating_sub(self.at) as u64)?;
        let space = |b: Option<&u8>| matches!(b, None | Some(b' ' | b'\t' | b'\n'));
        while self.at < end {
            let i = self.at;
            let Some(&b) = bytes.get(i) else { break };
            if b != b'\n' { self.first_content.get_or_insert(b); }
            if !matches!(b, b' ' | b'\t' | b'\n') {
                self.content_end = i + 1;
                // YAML style uses ASCII blanks. The command trims ECMAScript
                // whitespace after rendering, including a trailing BOM.
                if b.is_ascii() {
                    self.trim_end = i + 1;
                } else if b >= 0xc0 {
                    let (cp, len) = scalar(bytes, i);
                    if cp != 0xfeff && !char::from_u32(cp).is_some_and(char::is_whitespace) {
                        self.trim_end = i + len;
                    }
                }
            }
            if i == self.line_start && (root || key) {
                let line = bytes.get(i..).unwrap_or_default();
                self.marker |= line.starts_with(b"---") || line.starts_with(b"...")
                    || (root && b == b'%');
            }
            // Extra UTF-16 units in JSON spelling, used for the YAML line break threshold.
            self.extra += match b {
                8..=10 | 12 | 13 | b'"' | b'\\' => 1,
                0..=31 => 5,
                0xed if matches!(bytes.get(i + 1), Some(0xa0..=0xbf)) => 5,
                _ => 0,
            };
            self.numeric.take(b);
            // Count UTF-16 columns between possible block folds.
            if b != b'\n' && (b.is_ascii() || b >= 0xc0) {
                let units = 1 + usize::from(b >= 0xf0);
                self.columns += units;
                self.widest = self.widest.max(self.columns);
                if b == b' ' && i > self.line_start && bytes.get(i - 1) != Some(&b' ')
                    && !matches!(bytes.get(i + 1), None | Some(b' ' | b'\n')) {
                    self.word = 0;
                } else {
                    self.word += units;
                    self.longest = self.longest.max(self.word);
                }
            }
            match b {
                b'\n' => {
                    self.columns = 0;
                    self.word = 0;
                    self.multiline |= i + 1 != bytes.len();
                    self.keep = self.content_end <= self.line_start;
                    self.line_start = i + 1;
                }
                b'\t' => self.quote |= i == 0 || i + 1 == bytes.len(),
                b'\'' => self.single = true,
                b'"' => self.double = true,
                0..=31 | 127 => self.control = true,
                0xc2 if matches!(bytes.get(i + 1), Some(0x80..=0x9f)) => self.control = true,
                b':' if space(bytes.get(i + 1)) => self.quote = true,
                b'#' if space(i.checked_sub(1).and_then(|n| bytes.get(n))) => self.quote = true,
                0xed if matches!(bytes.get(i + 1), Some(0xa0..=0xbf)) => self.control = true,
                _ => {}
            }
            self.at += 1;
        }
        if self.at < bytes.len() { return Ok(None); }
        let reserved = matches!(bytes, b"" | b"~" | b"null" | b"Null" | b"NULL"
            | b"true" | b"True" | b"TRUE" | b"false" | b"False" | b"FALSE"
            | b".nan" | b".NaN" | b".NAN")
            || matches!(bytes.strip_prefix(b"+").or_else(|| bytes.strip_prefix(b"-")).unwrap_or(bytes),
                b".inf" | b".Inf" | b".INF");
        let indicator = bytes.first().is_some_and(|b| b" ,[]{}&*!|>'\"%@\x60".contains(b))
            || (matches!(bytes.first(), Some(b'-' | b'?')) && space(bytes.get(1)))
            || (key && self.marker);
        let newline = self.line_start != 0;
        let trailing_blank = newline && self.line_start < bytes.len() && self.content_end <= self.line_start;
        Ok(Some(if self.control || (key && newline) || trailing_blank {
            Style::Quoted
        } else if newline {
            Style::Literal
        } else if reserved || indicator || self.quote || self.numeric.complete() || bytes.ends_with(b" ") {
            if self.double && !self.single { Style::Single } else { Style::Quoted }
        } else if root && self.marker {
            Style::Literal
        } else {
            Style::Plain
        }))
    }
}

// The oracle reserves at least 20 columns for a continued scalar.
const LINE: usize = 80;
const PREFIX: usize = LINE - 20;
const SIMPLE_KEY: usize = 1024;

struct Payload {
    style: Style,
    fold: bool,
    used: Option<usize>,
    low: Option<[u8; 3]>,
    id: TextId,
    at: usize,
    pad: usize,
    end: usize,
}

impl Payload {
    // The next member separator (or record terminator) supplies the final LF.
    fn literal(id: TextId, bytes: &[u8], pad: usize, scan: &Scan, last: bool,
        meter: &mut Meter, out: &mut KChunks) -> Result<Self, QueryFail>
    {
        let body = bytes.strip_suffix(b"\n");
        // Decide the header before trimming. One column of overflow changes
        // the indicator without introducing a line break.
        let width = LINE - pad.min(PREFIX);
        let indented = matches!(scan.first_content, Some(b' ' | b'\t'));
        let header_only = body.is_some() && !scan.multiline && (indented || scan.widest == width + 1);
        let folded = scan.line_start != 0 && scan.widest > width && (header_only || (!indented && scan.longest <= width));
        let used = (folded && !header_only).then_some(pad.min(PREFIX));
        put(out, meter, if folded { b">" } else { b"|" })?;
        if scan.first_content == Some(b' ') && scan.content_end != 0 {
            put(out, meter, if pad == 0 { b"1" } else { b"2" })?;
        }
        if body.is_none() { put(out, meter, b"-")?; }
        else if scan.keep { put(out, meter, b"+")?; }
        // The command trims the document tail, including blank lines, before
        // appending its record separator. Never stage these bytes against the cap.
        let end = if last { scan.trim_end } else { body.unwrap_or(bytes).len() };
        if !last || end != 0 { put(out, meter, b"\n")?; }
        Ok(Self { id, at: 0, pad, end, style: Style::Literal, fold: false, low: None, used })
    }

    #[inline(never)]
    fn step(&mut self, values: &Values, pad: &mut usize, out: &mut KChunks, meter: &mut Meter)
        -> Result<bool, QueryFail>
    {
        let bytes = values.text(self.id);
        // A trimmed suffix can still push the last plain word past the margin.
        let body = if matches!(self.style, Style::Plain) && self.used.is_some() { bytes }
            else { bytes.get(..self.end).unwrap_or_default() };
        let tail = body.get(self.at..).unwrap_or_default();
        let piece = tail.get(..BYTE_CHUNK).unwrap_or(tail);
        meter.charge(piece.len() as u64)?;
        if matches!(self.style, Style::Quoted) || self.used.is_some() {
            if let Some(low) = self.low.take() { put(out, meter, &low)?; }
            self.flow(body, piece.len(), pad, out, meter)?;
            if self.low.is_some() || *pad != 0 { return Ok(false); }
            if self.at == self.end {
                match self.style {
                    Style::Quoted => put(out, meter, b"\"")?,
                    Style::Single => put(out, meter, b"'")?,
                    _ => {}
                }
            }
            return Ok(self.at >= self.end);
        }
        let n = piece.iter().position(|&b| b == b'\n');
        let count = n.map_or(piece.len(), |i| i + 1);
        put(out, meter, piece.get(..count).unwrap_or_default())?;
        self.at += count;
        if n.is_some() && body.get(self.at).is_some_and(|&b| b != b'\n') { *pad = self.pad; }
        if self.at == self.end && matches!(self.style, Style::Single) { put(out, meter, b"'")?; }
        Ok(self.at == self.end)
    }

    // Flush unchanged spans directly. A surrogate may straddle the piece boundary.
    fn flow(&mut self, bytes: &[u8], count: usize, pad: &mut usize,
        out: &mut KChunks, meter: &mut Meter) -> Result<(), QueryFail>
    {
        let first = self.at == 0;
        let mut start = self.at;
        let end = start + count;
        let mut space = None;
        while self.at < end {
            let i = self.at;
            let Some(&b) = bytes.get(i) else { break };
            let next = bytes.get(i + 1);
            let prev = i.checked_sub(1).and_then(|j| bytes.get(j));
            let surrogate = b == 0xed && matches!(next, Some(0xa0..=0xbf));
            self.at += 1;
            let hex = |n: u32| char::from_digit(n & 15, 16).unwrap_or('0') as u8;
            let buf;
            let double = matches!(self.style, Style::Quoted);
            let escape: &[u8] = match b {
                10 if matches!(self.style, Style::Literal) => {
                    put(out, meter, bytes.get(start..i).unwrap_or_default())?;
                    let extra = i != 0 && prev != Some(&10) && next.is_some();
                    put(out, meter, if extra { b"\n\n" } else { b"\n" })?;
                    self.used = Some(self.pad.min(PREFIX));
                    if next.is_some_and(|&c| c != 10) { *pad = self.pad; }
                    return Ok(());
                }
                _ if !double => b"",
                0 => b"\\0",
                7 => b"\\a",
                8 => b"\\b",
                9 => b"\\t",
                10 if self.fold && next.is_some() => {
                    put(out, meter, bytes.get(start..i).unwrap_or_default())?;
                    put(out, meter, if prev == Some(&10) { b"\n" } else { b"\n\n" })?;
                    self.used = self.used.map(|_| self.pad.min(PREFIX));
                    if next != Some(&10) || self.at + 1 == self.end { *pad = self.pad; }
                    return Ok(());
                }
                10 => b"\\n",
                11 => b"\\v",
                12 => b"\\f",
                13 => b"\\r",
                27 => b"\\e",
                0..=31 => {
                    let n = u32::from(b);
                    buf = [b'\\', b'x', hex(n >> 4), hex(n), 0, 0];
                    buf.get(..4).unwrap_or_default()
                }
                b' ' if next == Some(&10) && self.fold && prev == Some(&10) => b"\\\\ ",
                b' ' if next == Some(&10) || (self.fold && prev == Some(&10)) => b"\\ ",
                b'"' => b"\\\"",
                b'\\' => b"\\\\",
                _ if surrogate => {
                    let (n, len) = scalar(bytes, i);
                    self.at = i + len;
                    buf = [b'\\', b'u', b'd', hex(n >> 8), hex(n >> 4), hex(n)];
                    &buf
                }
                _ => b"",
            };
            // Flow scalars can break at spaces. Only double quotes allow a hard break. Keep
            // each escape intact and count UTF-16 columns, including the quotes.
            if let Some(used) = self.used {
                let units = if !escape.is_empty() { escape.len() } else if b < 0x80 { 1 } else {
                    let (cp, len) = scalar(bytes, i);
                    self.at = i + len;
                    if cp >= 0x10000 { 2 } else { 1 }
                };
                if b == b' ' && !matches!(prev, Some(b' ' | b'\t')) && !matches!(next, None | Some(b' ' | b'\t')) {
                    if i >= self.end { break; }
                    space = Some((i, out.len() + (i - start) as u64));
                }
                let tail = bytes.get(self.at..).unwrap_or_default();
                // Plain words may fill the line. A quoted hard break needs room for a backslash.
                let boundary = matches!(self.style, Style::Plain)
                    || (tail.first() == Some(&b' ') && !tail.starts_with(b"  "))
                    || matches!(tail.first(), Some(0..=31 | b'"' | b'\\'))
                    || matches!(tail, [0xed, 0xa0..=0xbf, ..]);
                let fits = used + units < LINE
                    || (used + units == LINE && (boundary || (first && tail.is_empty())));
                let blanks = double && space.is_none() && b == b' ' && escape.is_empty();
                if !fits && (double || space.is_some()) && !(blanks && next == Some(&b' ')) {
                    // An escape may already have flushed text after the last space.
                    let (cut, mark) = space.unwrap_or((i + usize::from(blanks), out.len()));
                    if cut < start { out.truncate(mark); }
                    else { put(out, meter, bytes.get(start..cut).unwrap_or_default())?; }
                    // The oracle can fold between UTF-16 halves. The text
                    // channel carries generated halves with its 0xf5 sentinel.
                    if space.is_none() && b >= 0xf0 && used + 2 == LINE {
                        let n = scalar(bytes, i).0.saturating_sub(0x10000);
                        let half = |v: u32| [0xf5, 0x80 | (v >> 6) as u8, 0x80 | (v & 63) as u8];
                        put(out, meter, &half(n >> 10))?;
                        self.low = Some(half(0x400 | (n & 0x3ff)));
                    } else {
                        self.at = cut + usize::from(space.is_some());
                    }
                    put(out, meter, if space.is_some() { b"\n" } else { b"\\\n" })?;
                    self.used = Some(self.pad.min(PREFIX) + usize::from(self.low.is_some()));
                    *pad = self.pad;
                    return Ok(());
                }
                self.used = Some(used + units);
            }
            if escape.is_empty() { continue; }
            put(out, meter, bytes.get(start..i).unwrap_or_default())?;
            put(out, meter, escape)?;
            start = self.at;
        }
        put(out, meter, bytes.get(start..self.at.min(self.end)).unwrap_or_default())
    }
}

enum Phase {
    Open(Value),
    Member(Option<TextId>, Value),
    Colon(Value),
    // Wait for a present key before starting a block under a mapping key.
    FirstKey { after_colon: bool },
    Next,
    Done,
}

pub(crate) struct YamlWriter {
    walk: Walk,
    phase: Phase,
    width: usize,
    column: usize,
    // Unvisited members across all open containers.
    remaining: usize,
    pad: usize,
    scan: Option<(TextId, Scan)>,
    payload: Option<Payload>,
    key_prefix: Option<usize>,
    number: KString,
}

impl YamlWriter {
    pub(crate) fn new(root: Value, doc: &Doc<'_>) -> Self {
        let budget = doc.values.budget();
        Self {
            walk: Walk::new(budget), phase: Phase::Open(root),
            width: match doc.options.indent { 0 => 2, n => usize::from(n) },
            column: 0, remaining: 0, pad: 0,
            scan: None, payload: None, key_prefix: None, number: KString::new_in(budget),
        }
    }

    fn payload(&mut self, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
        let meter = &mut *doc.meter;
        if self.pad != 0 {
            let count = self.pad.min(BYTE_CHUNK);
            put(out, meter, [b' '; BYTE_CHUNK].get(..count).unwrap_or_default())?;
            self.pad -= count;
        } else if let Some((id, scan)) = &mut self.scan {
            let key = matches!(self.phase, Phase::Colon(..));
            let bytes = doc.values.text(*id);
            let root = self.walk.is_root();
            if let Some(style) = scan.step(bytes, key, root, meter)? {
                let last = !key && self.remaining == 0;
                let plain = matches!(style, Style::Plain);
                let length = doc.values.units(*id) + match style {
                    Style::Plain => 0, Style::Single => 2, _ => scan.extra + 2,
                };
                // Test the continuation width before counting the key on the first line.
                let wrap = !key && length + self.column.min(PREFIX) > LINE + 1;
                let end = if last && plain { scan.trim_end } else { bytes.len() };
                if end == 0 && plain {
                    self.scan = None;
                    if root { self.phase = Phase::Done; }
                    return Ok(());
                }
                // Delay the separator until we know it survives document trimming.
                if scan.separator {
                    scan.separator = false;
                    if wrap && self.key_prefix.is_some_and(|n| n > PREFIX) {
                        self.key_prefix = None;
                        put(out, meter, b"\n")?;
                        self.pad = self.column;
                        return Ok(());
                    }
                    put(out, meter, b" ")?;
                }
                match style {
                    Style::Literal => {
                        let pad = if scan.marker { 2 } else { self.column };
                        let literal = Payload::literal(*id, bytes, pad, scan, last, meter, out)?;
                        if !last || literal.end != 0 { self.pad = literal.pad; }
                        self.payload = Some(literal);
                    }
                    _ => {
                        let prefix = self.key_prefix.take().unwrap_or(self.column);
                        if key {
                            if length > SIMPLE_KEY { put(out, meter, b"? ")?; }
                            self.key_prefix = Some(length + 2);
                        }
                        match style {
                            Style::Single => put(out, meter, b"'")?,
                            Style::Quoted => put(out, meter, b"\"")?,
                            _ => {}
                        }
                        let fold = !key && length >= 40;
                        let used = wrap.then_some(if plain { prefix } else { prefix.min(PREFIX) + 1 });
                        self.payload = Some(Payload { id: *id, style, at: 0, pad: self.column,
                            end, fold, low: None, used });
                    }
                }
                self.scan = None;
            }
        } else if let Some(payload) = &mut self.payload {
            if payload.step(doc.values, &mut self.pad, out, meter)? {
                if self.key_prefix.is_some_and(|n| n > SIMPLE_KEY + 2) {
                    put(out, meter, b"\n")?;
                    self.pad = self.column.saturating_sub(self.width);
                    self.key_prefix = None;
                }
                self.payload = None;
            }
        }
        Ok(())
    }

    fn open(&mut self, value: Value, doc: &mut Doc<'_>, out: &mut KChunks)
        -> Result<(), QueryFail>
    {
        self.phase = Phase::Next;
        let meter = &mut *doc.meter;
        match value {
            Value::Missing if self.walk.is_root() => {
                self.phase = Phase::Done;
                Ok(())
            }
            // Sequence slots retain their position. Mapping entries are skipped in advance.
            Value::Missing | Value::Null => put(out, meter, b"null"),
            Value::Bool(true) => put(out, meter, b"true"),
            Value::Bool(false) => put(out, meter, b"false"),
            Value::Num(n) => number(n, out, meter, &mut self.number),
            Value::Text(id) => {
                self.scan = Some((id, Scan { separator: !self.walk.is_root(), ..Scan::default() }));
                Ok(())
            }
            Value::Array(id) if doc.values.array(id).is_empty() => put(out, meter, b"[]"),
            Value::Object(id) if doc.values.object_len(id) == 0 => put(out, meter, b"{}"),
            Value::Array(id) => {
                self.remaining += doc.values.array(id).len();
                self.column = self.column.saturating_add(2);
                self.walk.push_array(id, meter)
            }
            Value::Object(id) => {
                // The shared walk ranks up to ten decimal bytes per key and
                // reserves comparison work before sorting the index view.
                meter.charge((doc.values.object_len(id) as u64).saturating_mul(10))?;
                self.phase = Phase::FirstKey { after_colon: false };
                self.remaining += doc.values.object_len(id);
                self.column = self.column.saturating_add(self.width);
                self.walk.push_object(id, doc.values, false, doc.values.budget(), meter)
            }
        }
    }

    // A dash and its separator always occupy two columns.
    fn unit(&self, array: bool) -> usize {
        if array { 2 } else { self.width }
    }

    fn advance(&mut self, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
        match self.phase {
            Phase::Open(value) => self.open(value, doc, out)?,
            Phase::Next | Phase::FirstKey { .. } => match self.walk.step(doc.values) {
                Some(Step::Member { first, key, value, .. }) => {
                    self.key_prefix = None;
                    self.remaining -= 1;
                    if key.is_some() && value == Value::Missing { return Ok(()); }
                    let newline = match self.phase {
                        Phase::FirstKey { after_colon } => after_colon,
                        _ => !first,
                    };
                    if newline {
                        put(out, doc.meter, b"\n")?;
                        self.pad = self.column.saturating_sub(self.unit(key.is_none()));
                    }
                    self.phase = Phase::Member(key, value);
                }
                Some(Step::Close { bracket, .. }) => {
                    if let Phase::FirstKey { after_colon } = self.phase {
                        put(out, doc.meter, if after_colon { b" {}" } else { b"{}" })?;
                        self.phase = Phase::Next;
                    }
                    self.column = self.column.saturating_sub(self.unit(bracket == b']'));
                }
                None => {
                    if !doc.options.flags.join { put(out, doc.meter, b"\n")?; }
                    self.phase = Phase::Done;
                }
            },
            Phase::Member(Some(key), value) => {
                self.scan = Some((key, Scan::default()));
                self.phase = Phase::Colon(value);
            }
            Phase::Member(None, value) => {
                put(out, doc.meter, if matches!(value, Value::Text(_)) { b"-" } else { b"- " })?;
                self.phase = Phase::Open(value);
            }
            Phase::Colon(value) => {
                if matches!(value, Value::Text(_)) {
                    put(out, doc.meter, b":")?;
                } else if matches!(value, Value::Object(id) if doc.values.object_len(id) != 0) {
                    self.key_prefix = None;
                    put(out, doc.meter, b":")?;
                    self.open(value, doc, out)?;
                    self.phase = Phase::FirstKey { after_colon: true };
                    return Ok(());
                } else if matches!(value, Value::Array(id) if !doc.values.array(id).is_empty()) {
                    self.key_prefix = None;
                    put(out, doc.meter, b":\n")?;
                    self.pad = self.column;
                } else {
                    put(out, doc.meter, b": ")?;
                }
                self.phase = Phase::Open(value);
            }
            Phase::Done => {}
        }
        Ok(())
    }

    /// Keep the same document and staged chunks until completion. Cancellation
    /// drops the writer and chunks without flushing any part of this result.
    pub(crate) fn poll(&mut self, doc: &mut Doc<'_>, out: &mut KChunks,
        mut should_yield: impl FnMut() -> bool) -> Result<bool, QueryFail>
    {
        for _ in 0..64 {
            if matches!(self.phase, Phase::Done) { return Ok(true); }
            if should_yield() { break; }
            doc.meter.charge(1)?;
            if self.pad != 0 || self.scan.is_some() || self.payload.is_some() {
                self.payload(doc, out)?;
            } else {
                // Never batch multiple wide ordered-key views in a single poll.
                let wide = matches!(self.phase, Phase::Open(Value::Object(id)) | Phase::Colon(Value::Object(id))
                    if doc.values.object_len(id) > BYTE_CHUNK);
                self.advance(doc, out)?;
                if wide { break; }
            }
        }
        Ok(matches!(self.phase, Phase::Done))
    }
}

/// Y1 document interface. Command frames resume YamlWriter directly.
pub(crate) fn write(root: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
    let mut writer = YamlWriter::new(root, doc);
    while !writer.poll(doc, out, || false)? {}
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use super::super::y_format::{Csv, Format, Scanner, Scan as Args, Write};
    use crate::cmd::jq_core::{Caps, JsonMode, Next, Reader, Style as JsonStyle, Writer};
    use crate::fiber::Fail;
    use crate::limits::Resolved;
    use crate::mem::{Budget, LimitId};
    use crate::util::bytes_in;

    type Test<T = ()> = Result<T, &'static str>;

    fn budget() -> Test<Budget> {
        crate::mem::testing::reset(1 << 30);
        Budget::root(LimitId(40), 1 << 40).map_err(|_| "budget")
    }

    fn read(src: &[u8], values: &mut Values, meter: &mut Meter) -> Test<Value> {
        let mut reader = Reader::new(src, JsonMode::Single, values.budget()).map_err(|_| "reader")?;
        let Ok(Next::Item(value)) = reader.next(values, meter) else { return Err("input") };
        Ok(value)
    }

    pub(in super::super) fn field(root: Value, name: &[u8], values: &mut Values) -> Test<Value> {
        let Value::Object(id) = root else { return Err("object") };
        let key = values.try_text(name, name.len() as u32).map_err(|_| "field")?;
        values.object_get(id, key).ok_or("missing field")
    }

    pub(in super::super) fn text(root: Value, name: &[u8], values: &mut Values) -> Test<Vec<u8>> {
        let Value::Text(id) = field(root, name, values)? else { return Err("text") };
        Ok(values.text(id).to_vec())
    }

    pub(in super::super) fn steps(src: &[u8], values: &mut Values, meter: &mut Meter) -> Test<Vec<Value>> {
        let root = read(src, values, meter)?;
        let Value::Array(id) = field(root, b"steps", values)? else { return Err("steps") };
        Ok(values.array(id).to_vec())
    }

    fn single_ticks(root: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Test {
        let mut writer = YamlWriter::new(root, doc);
        for _ in 0..10000 {
            let mut spent = false;
            match writer.poll(doc, out, || core::mem::replace(&mut spent, true)) {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(_) => return Err("writer failed"),
            }
        }
        Err("stalled")
    }

    // Y3 supplies the YAML reader at integration. Bind each recorded YAML
    // input here to its decoded value and run the actual scanner and writers.
    fn replay(case: &[u8], snap: &[u8]) -> Test {
        let budget = budget()?;
        let limits = Resolved::of_profile(0);
        let mut meter = Meter::new(Caps::of_limits(&limits), &budget);
        let mut values = Values::new_in(&budget);
        let mut csv = Csv::new(&limits);
        let inputs = steps(case, &mut values, &mut meter)?;
        let expected = steps(snap, &mut values, &mut meter)?;
        if inputs.is_empty() || inputs.len() != expected.len() { return Err("step count"); }
        for (step, snap) in inputs.into_iter().zip(expected) {
            let script = text(step, b"script", &mut values)?;
            let args = script.split(|&b| b == b' ').skip(1)
                .map(|w| bytes_in(w, &budget).map_err(|_| "argument")).collect::<Test<Vec<_>>>()?;
            let Ok(Args::Ready(options)) = Scanner::default().poll(&args, &mut meter, || false)
                else { return Err("options") };
            let stdin = text(step, b"stdin", &mut values)?;
            let json: &[u8] = match stdin.as_slice() {
                _ if options.input == Format::Json => &stdin,
                b"x: {a: [1, 2]}" => br#"{"x":{"a":[1,2]}}"#,
                b"x: [a,b]" => br#"{"x":["a","b"]}"#,
                b"'true'" => br#""true""#,
                b"[a, b]" => br#"["a","b"]"#,
                b"a: [1, 2]" => br#"{"a":[1,2]}"#,
                b"a: b" => br#"{"a":"b"}"#,
                _ => return Err("unexpected YAML fixture"),
            };
            let root = read(json, &mut values, &mut meter)?;
            let mut out = KChunks::new_in(&budget);
            let mut doc = Doc { options: &options, values: &mut values, meter: &mut meter, csv: &mut csv };
            if options.output == Format::Json {
                let mut writer = Writer::new(JsonStyle::default(), &budget);
                if !matches!(writer.poll(root, doc.values, doc.meter, &mut out), Ok(Next::End)) {
                    return Err("JSON result");
                }
            } else if options.flags.join {
                let Value::Array(id) = root else { return Err("joined stream") };
                for item in doc.values.array(id).to_vec() { single_ticks(item, &mut doc, &mut out)?; }
            } else {
                single_ticks(root, &mut doc, &mut out)?;
            }
            if out.chunks().flatten().copied().ne(text(snap, b"stdout", &mut values)?)
                || !text(snap, b"stderr", &mut values)?.is_empty()
                || field(snap, b"exitCode", &mut values)? != Value::Num(0.0) {
                return Err("recorded result");
            }
        }
        Ok(())
    }

    #[test]
    fn emit_07() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b1-s4/07-emit.case.json"),
            include_bytes!("../../../../test/cases/l15b1-s4/07-emit.snap.json"))
    }

    #[test]
    fn styles_08() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b1-s4/08-styles.case.json"),
            include_bytes!("../../../../test/cases/l15b1-s4/08-styles.snap.json"))
    }

    #[test]
    fn render_regressions_08b() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b1-s4/08b-render-regressions.case.json"),
            include_bytes!("../../../../test/cases/l15b1-s4/08b-render-regressions.snap.json"))
    }

    #[test]
    fn document_tail_08c() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b1-s4/08c-document-tail.case.json"),
            include_bytes!("../../../../test/cases/l15b1-s4/08c-document-tail.snap.json"))
    }

    #[test]
    fn trimmed_bytes_do_not_consume_output_capacity() -> Test {
        let tail = "\u{feff}".repeat(BYTE_CHUNK);
        check(["\"", &tail, "\""].concat().as_bytes(), b"")?;
        check([r#"{""#, &"k".repeat(65), r#"":""#, &tail, r#""}"#].concat().as_bytes(),
            [&"k".repeat(65), ":\n"].concat().as_bytes())?;
        check([r#"["x\n"#, &tail, r#"\n"]"#].concat().as_bytes(), b"- |\n  x\n")
    }

    #[test]
    fn single_line_block_width_before_trimming() -> Test {
        for (n, expected) in [(80, "|\n"), (81, ">\n"), (82, "|\n")] {
            let src = ["\"", &"\u{feff}".repeat(n), "\\n\""].concat();
            check(src.as_bytes(), expected.as_bytes())?;
        }
        Ok(())
    }

    fn check(src: &[u8], expected: &[u8]) -> Test {
        check_at(2, src, expected)
    }

    fn check_at(indent: u8, src: &[u8], expected: &[u8]) -> Test {
        let budget = budget()?;
        let limits = Resolved::of_profile(0);
        let mut caps = Caps::of_limits(&limits);
        let mut meter = Meter::new(caps, &budget);
        let mut values = Values::new_in(&budget);
        let root = read(src, &mut values, &mut meter)?;
        let Ok(Args::Ready(mut options)) = Scanner::default().poll(&[], &mut meter, || false)
            else { return Err("defaults") };
        options.indent = indent;
        let mut csv = Csv::new(&limits);
        let render: Write = write;
        for short in [false, true] {
            caps.output = (expected.len() as u64).saturating_sub(u64::from(short));
            let mut out = KChunks::new_in(&budget);
            let mut meter = Meter::new(caps, &budget);
            let mut doc = Doc { options: &options, values: &mut values, meter: &mut meter, csv: &mut csv };
            if short {
                if expected.is_empty() { break; }
                if !matches!(render(root, &mut doc, &mut out),
                    Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxOutputSize", .. })))
                    || out.len() > caps.output {
                    return Err("output beyond cap");
                }
            } else {
                single_ticks(root, &mut doc, &mut out)?;
                if out.chunks().flatten().copied().ne(expected.iter().copied()) {
                    return Err("wrong spelling at exact cap");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn ordered_keys_and_ambiguous_strings() -> Test {
        check(br#"{"z":[[],{}],"10":true,"2":false,"null":"~","a: b":-1.5}"#,
            b"\"2\": false\n\"10\": true\nz:\n  - []\n  - {}\n\"null\": \"~\"\n\"a: b\": -1.5\n")?;
        check(br#"["1e3","-0.5","0xff","False","foo #bar","yes","2024-01-02","x:y","a\tb"]"#,
            b"- \"1e3\"\n- \"-0.5\"\n- \"0xff\"\n- \"False\"\n- \"foo #bar\"\n- yes\n- 2024-01-02\n- x:y\n- a\tb\n")
    }

    #[test]
    fn yaml_double_escapes() -> Test {
        check(br#""\u0000\u0007\u000b\u001b\u0001\u000f\u001a\u001f\b\t\r\f\n""#,
            b"\"\\0\\a\\v\\e\\x01\\x0f\\x1a\\x1f\\b\\t\\r\\f\\n\"\n")?;
        let prefix = "x".repeat(BYTE_CHUNK - 1);
        let src = ["\"", &prefix, r#"\ud800\\\"\u001b""#].concat();
        let line = ["\\\n", &"x".repeat(79)].concat();
        let expected = ["\"", &"x".repeat(78), &line.repeat(2), "\\\n",
            &"x".repeat(19), "\\ud800\\\\\\\"\\e\"\n"].concat();
        check(src.as_bytes(), expected.as_bytes())
    }

    #[test]
    fn continuation_between_utf16_halves() -> Test {
        let face = "😀";
        let src = ["\"", &face.repeat(95), "\\u0001\""].concat();
        let mut expected = ["\"", &face.repeat(39), "\\\n", &face.repeat(39)].concat().into_bytes();
        expected.extend_from_slice(b"\xf5\x80\xbd\\\n\xf5\x98\x80");
        expected.extend_from_slice(face.repeat(16).as_bytes());
        expected.extend_from_slice(b"\\x01\"\n");
        check(src.as_bytes(), &expected)
    }

    #[test]
    fn quoted_continuations() -> Test {
        let word = "w".repeat(50);
        let plain = ["\"", &word, " ", &word, "\""].concat();
        check(plain.as_bytes(), [word.as_str(), "\n", &word, "\n"].concat().as_bytes())?;
        let run = "x".repeat(90);
        let src = [r#"[""#, &run, r#"\u0085",{"k":""#, &run, r#"\u0001"}]"#].concat();
        let expected = ["- \"", &"x".repeat(76), "\\\n  ", &"x".repeat(14), "\u{85}\"\n- k: \"",
            &"x".repeat(75), "\\\n    ", &"x".repeat(15), "\\x01\"\n"].concat();
        check(src.as_bytes(), expected.as_bytes())
    }

    #[test]
    fn tabs_and_c1_controls() -> Test {
        check(br#"{"a\tb":"a\t\tb","b":["\t","\ta","a\t","a\t ","a:\tb","a\t#b"]}"#,
            b"a\tb: a\t\tb\nb:\n  - \"\\t\"\n  - \"\\ta\"\n  - \"a\\t\"\n  - \"a\\t \"\n  - \"a:\\tb\"\n  - \"a\\t#b\"\n")?;
        check(br#"["x\n\ty\n","\tx\ny\n"," \t x\n","\t\n","a\nb\tc\nd\n"]"#,
            b"- |\n  x\n  \ty\n- |\n  \tx\n  y\n- |2\n   \t x\n- |+\n  \t\n- |\n  a\n  b\tc\n  d\n")?;
        check(br#"["\u0080","a\u0085\nb\n","\u009f","\u00a0"]"#,
            b"- \"\xc2\x80\"\n- \"a\xc2\x85\\nb\\n\"\n- \"\xc2\x9f\"\n-\n")
    }

    #[test]
    fn document_markers_and_quote_choice() -> Test {
        check(br#""---""#, b"|-\n  ---\n")?;
        check_at(4, br#""...foo""#, b"|-\n  ...foo\n")?;
        check(br#""x\n---\n""#, b"|\n  x\n  ---\n")?;
        check(br#"{"---":"...","...foo":["---foo","...","---: x"]}"#,
            b"\"---\": ...\n\"...foo\":\n  - ---foo\n  - ...\n  - \"---: x\"\n")?;
        check(br#"{"\"foo":["\"","\"hi\""," \"a","a\"b","\"a'b","\"a\nb"]}"#,
            b"'\"foo':\n  - '\"'\n  - '\"hi\"'\n  - ' \"a'\n  - a\"b\n  - \"\\\"a'b\"\n  - |-\n    \"a\n    b\n")
    }

    #[test]
    fn dash_columns_and_literal_indicators() -> Test {
        check_at(4, br#"[{"x":1,"y":2},[1,2],{"s":" x\ny\n"}]"#,
            b"- x: 1\n  y: 2\n- - 1\n  - 2\n- s: |2\n       x\n      y\n")?;
        check_at(3, br#"{"b":[1,{"c":"x\ny\n"}]}"#, b"b:\n   - 1\n   - c: |\n        x\n        y\n")?;
        check_at(32, br#"{"s":" x\ny\n"}"#,
            b"s: |2\n                                 x\n                                y\n")?;
        check_at(4, br#"" x\ny\n""#, b"|1\n x\ny\n")
    }

    #[test]
    fn blank_literal_lines_and_document_tail() -> Test {
        check(br#"["\n","\na\n","\n\n x\n","\nx\n\n",0]"#,
            b"- |+\n  \n- |\n  \n  a\n- |2\n  \n\n   x\n- |+\n  \n  x\n\n- 0\n")?;
        check(br#"{"a":["\n"]}"#, b"a:\n  - |+\n")?;
        check(br#""\na\n""#, b"|\n\na\n")
    }

    #[test]
    fn chunk_boundaries_and_literal_lines() -> Test {
        let key = "k".repeat(4 * BYTE_CHUNK - 1);
        let digits = "9".repeat(3 * BYTE_CHUNK);
        let src = [r#"{""#, &key, r#": v":""#, &digits, r#""}"#].concat();
        let line = ["\\\n  ", &"9".repeat(77)].concat();
        let expected = ["? \"", &key, ": v\"\n: \"", &"9".repeat(76), &line.repeat(8),
            "\\\n  ", &"9".repeat(76), "\"\n"].concat();
        check(src.as_bytes(), expected.as_bytes())?;
        let src = [r#"[""#, &key, r#"π\n\nend\n","b\nc","x\n\n"]"#].concat();
        let expected = ["- |\n  ", &key, "π\n\n  end\n- |-\n  b\n  c\n- |+\n  x\n"].concat();
        check(src.as_bytes(), expected.as_bytes())
    }

    #[test]
    fn deep_walk_cancellation_and_typed_limits() -> Test {
        let budget = budget()?;
        let limits = Resolved::of_profile(0);
        let mut caps = Caps::of_limits(&limits);
        let mut meter = Meter::new(caps, &budget);
        let mut values = Values::new_in(&budget);
        let mut root = Value::Null;
        for _ in 0..512 {
            let array = values.try_array().map_err(|_| "array")?;
            values.try_push(array, root).map_err(|_| "member")?;
            root = Value::Array(array);
        }
        let Ok(Args::Ready(options)) = Scanner::default().poll(&[], &mut meter, || false)
            else { return Err("defaults") };
        let mut csv = Csv::new(&limits);
        let before = budget.used();
        {
            let mut doc = Doc { options: &options, values: &mut values, meter: &mut meter, csv: &mut csv };
            let mut out = KChunks::new_in(&budget);
            let mut writer = YamlWriter::new(root, &doc);
            if !matches!(writer.poll(&mut doc, &mut out, || true), Ok(false)) || !out.is_empty()
                || !matches!(writer.poll(&mut doc, &mut out, || false), Ok(false)) || out.is_empty() {
                return Err("fuel");
            }
        }
        if budget.used() != before { return Err("cancelled writer retained memory"); }
        for (depth, work, string, expected) in [
            (512, caps.work, caps.string, ""),
            (511, caps.work, caps.string, "maxQueryDepth"),
            (512, 0, caps.string, "maxWorkUnits"),
            (512, caps.work, 1028, "maxStringLength"),
        ] {
            caps.depth = depth;
            caps.work = work;
            caps.string = string;
            let mut meter = Meter::new(caps, &budget);
            let mut out = KChunks::new_in(&budget);
            let mut doc = Doc { options: &options, values: &mut values, meter: &mut meter, csv: &mut csv };
            match write(root, &mut doc, &mut out) {
                Ok(()) if expected.is_empty() && out.len() == 1029 => {}
                Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) if limit == expected => {}
                _ => return Err("typed limit"),
            }
        }
        Ok(())
    }

    #[test]
    fn mixed_results_share_the_output_cap() -> Test {
        let budget = budget()?;
        let limits = Resolved::of_profile(0);
        let mut caps = Caps::of_limits(&limits);
        let mut values = Values::new_in(&budget);
        let mut meter = Meter::new(caps, &budget);
        let root = read(br#"{"k":[{"a":1,"b":2}],"s":" x\ny\n"}"#, &mut values, &mut meter)?;
        let args = [bytes_in(b"-I", &budget).map_err(|_| "flag")?,
            bytes_in(b"1", &budget).map_err(|_| "indent")?];
        let Ok(Args::Ready(options)) = Scanner::default().poll(&args, &mut meter, || false)
            else { return Err("options") };
        let expected = b"null\nk:\n - a: 1\n   b: 2\ns: |2\n  x\n y\n";
        let mut csv = Csv::new(&limits);
        caps.output = expected.len() as u64;
        let mut meter = Meter::new(caps, &budget);
        let mut out = KChunks::new_in(&budget);
        let mut doc = Doc { options: &options, values: &mut values, meter: &mut meter, csv: &mut csv };
        single_ticks(Value::Null, &mut doc, &mut out)?;
        single_ticks(root, &mut doc, &mut out)?;
        if !matches!(write(Value::Null, &mut doc, &mut out),
            Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxOutputSize", .. })))
            || out.chunks().flatten().ne(expected) {
            return Err("aggregate cap");
        }
        Ok(())
    }

    #[test]
    fn oversized_literal_stops_before_a_second_output_chunk() -> Test {
        let budget = budget()?;
        let limits = Resolved::of_profile(0);
        let mut caps = Caps::of_limits(&limits);
        caps.output = KChunks::CHUNK as u64;
        let mut meter = Meter::new(caps, &budget);
        let mut values = Values::new_in(&budget);
        let src = "word\n".repeat(KChunks::CHUNK);
        let id = values.try_text(src.as_bytes(), src.len() as u32).map_err(|_| "payload")?;
        let Ok(Args::Ready(options)) = Scanner::default().poll(&[], &mut meter, || false)
            else { return Err("defaults") };
        let mut csv = Csv::new(&limits);
        let mut out = KChunks::new_in(&budget);
        let mut doc = Doc { options: &options, values: &mut values, meter: &mut meter, csv: &mut csv };
        let mut writer = YamlWriter::new(Value::Text(id), &doc);
        if !matches!(writer.poll(&mut doc, &mut out, || false), Ok(false)) || !out.is_empty() {
            return Err("unbounded scan");
        }
        for _ in 0..2000 {
            match writer.poll(&mut doc, &mut out, || false) {
                Ok(false) => {}
                Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxOutputSize", .. }))
                    if out.chunk_count() == 1 && out.len() <= caps.output => return Ok(()),
                _ => return Err("output cap"),
            }
        }
        Err("stalled")
    }
}
