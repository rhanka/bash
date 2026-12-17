//! L15b-1 §5.3. Stage one YAML result from the invocation's jq arena.
use super::y_format::Doc;
use crate::cmd::jq_core::{emit::{number, put}, text::Text, walk::{Step, Walk},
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
    newline: bool,
    control: bool,
    first_content: Option<u8>,
}

enum Style {
    Plain,
    Quoted,
    Literal,
}

impl Scan {
    // Look across piece boundaries for mapping separators and comments.
    fn step(&mut self, bytes: &[u8], key: bool, meter: &mut Meter)
        -> Result<Option<Style>, QueryFail>
    {
        let end = self.at.saturating_add(BYTE_CHUNK).min(bytes.len());
        meter.charge(end.saturating_sub(self.at) as u64)?;
        let space = |b: Option<&u8>| matches!(b, None | Some(b' ' | b'\t' | b'\n'));
        while self.at < end {
            let i = self.at;
            let Some(&b) = bytes.get(i) else { break };
            if b != b'\n' { self.first_content.get_or_insert(b); }
            self.numeric.take(b);
            match b {
                b'\n' => self.newline = true,
                0..=31 | 127 => self.control = true,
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
            || bytes.starts_with(b"---") || bytes.starts_with(b"...");
        Ok(Some(if self.control || (key && self.newline) {
            Style::Quoted
        } else if self.newline {
            Style::Literal
        } else if reserved || indicator || self.quote || self.numeric.complete() || bytes.ends_with(b" ") {
            Style::Quoted
        } else {
            Style::Plain
        }))
    }
}

struct Literal {
    id: TextId,
    at: usize,
    pad: usize,
}

impl Literal {
    // The next member separator (or record terminator) supplies the final LF.
    fn start(id: TextId, bytes: &[u8], width: usize, column: usize, leading_space: bool,
        meter: &mut Meter, out: &mut KChunks) -> Result<Self, QueryFail>
    {
        let marker: &[u8] = if !bytes.ends_with(b"\n") { b"-" }
            else if bytes == b"\n" || bytes.ends_with(b"\n\n") { b"+" }
            else { b"" };
        put(out, meter, b"|")?;
        // Without an explicit indicator the reader would eat leading spaces.
        let mut pad = column.max(width);
        if leading_space {
            let unit = width.min(9);
            put(out, meter, &[b'0' + unit as u8])?;
            pad = pad.saturating_sub(width).saturating_add(unit);
        }
        put(out, meter, marker)?;
        put(out, meter, b"\n")?;
        Ok(Self { id, at: 0, pad })
    }

    fn step(&mut self, values: &Values, pad: &mut usize, out: &mut KChunks, meter: &mut Meter)
        -> Result<bool, QueryFail>
    {
        let bytes = values.text(self.id);
        let body = bytes.strip_suffix(b"\n").unwrap_or(bytes);
        let tail = body.get(self.at..).unwrap_or_default();
        let piece = tail.get(..BYTE_CHUNK).unwrap_or(tail);
        meter.charge(piece.len() as u64)?;
        let n = piece.iter().position(|&b| b == b'\n');
        let count = n.map_or(piece.len(), |i| i + 1);
        put(out, meter, piece.get(..count).unwrap_or_default())?;
        self.at += count;
        if n.is_some() && body.get(self.at).is_some_and(|&b| b != b'\n') { *pad = self.pad; }
        Ok(self.at == body.len())
    }
}

enum Phase {
    Open(Value),
    Member(Option<TextId>, Value),
    Colon(Value),
    Next,
    Done,
}

fn block(value: Value, values: &Values) -> bool {
    match value {
        Value::Array(id) => !values.array(id).is_empty(),
        Value::Object(id) => values.object_len(id) != 0,
        _ => false,
    }
}

pub(crate) struct YamlWriter {
    walk: Walk,
    phase: Phase,
    width: usize,
    column: usize,
    pad: usize,
    scan: Option<(TextId, Scan)>,
    literal: Option<Literal>,
    text: Text,
    number: KString,
}

impl YamlWriter {
    pub(crate) fn new(root: Value, doc: &Doc<'_>) -> Self {
        let budget = doc.values.budget();
        Self {
            walk: Walk::new(budget), phase: Phase::Open(root),
            width: match doc.options.indent { 0 => 2, n => usize::from(n) },
            column: 0, pad: 0,
            scan: None, literal: None, text: Text::new(budget), number: KString::new_in(budget),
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
            if let Some(style) = scan.step(bytes, key, meter)? {
                match style {
                    Style::Literal => {
                        let literal = Literal::start(*id, bytes, self.width, self.column,
                            scan.first_content == Some(b' '), meter, out)?;
                        if !bytes.starts_with(b"\n") { self.pad = literal.pad; }
                        self.literal = Some(literal);
                    }
                    _ => self.text.start(*id, matches!(style, Style::Quoted), doc.values, out, meter)?,
                }
                self.scan = None;
            }
        } else if let Some(literal) = &mut self.literal {
            if literal.step(doc.values, &mut self.pad, out, meter)? {
                self.literal = None;
            }
        } else {
            self.text.step(doc.values, out, meter)?;
        }
        Ok(())
    }
}

impl YamlWriter {
    fn open(&mut self, value: Value, doc: &mut Doc<'_>, out: &mut KChunks)
        -> Result<(), QueryFail>
    {
        self.phase = Phase::Next;
        let meter = &mut *doc.meter;
        match value {
            Value::Null => put(out, meter, b"null"),
            Value::Bool(true) => put(out, meter, b"true"),
            Value::Bool(false) => put(out, meter, b"false"),
            Value::Num(n) => number(n, out, meter, &mut self.number),
            Value::Text(id) => {
                self.scan = Some((id, Scan::default()));
                Ok(())
            }
            Value::Array(id) if doc.values.array(id).is_empty() => put(out, meter, b"[]"),
            Value::Object(id) if doc.values.object_len(id) == 0 => put(out, meter, b"{}"),
            Value::Array(id) => {
                self.column = self.column.saturating_add(self.width.max(2));
                self.walk.push_array(id, meter)
            }
            Value::Object(id) => {
                // The shared walk ranks up to ten decimal bytes per key and
                // reserves comparison work before sorting the index view.
                meter.charge((doc.values.object_len(id) as u64).saturating_mul(10))?;
                self.column = self.column.saturating_add(self.width);
                self.walk.push_object(id, doc.values, false, doc.values.budget(), meter)
            }
        }
    }

    // A dash and its separator always occupy at least two columns.
    fn unit(&self, array: bool) -> usize {
        if array { self.width.max(2) } else { self.width }
    }

    fn advance(&mut self, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
        match self.phase {
            Phase::Open(value) => self.open(value, doc, out)?,
            Phase::Next => match self.walk.step(doc.values) {
                Some(Step::Member { first, key, value, .. }) => {
                    if !first {
                        put(out, doc.meter, b"\n")?;
                        self.pad = self.column.saturating_sub(self.unit(key.is_none()));
                    }
                    self.phase = Phase::Member(key, value);
                }
                Some(Step::Close { bracket, .. }) => {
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
                put(out, doc.meter, b"- ")?;
                if block(value, doc.values) { self.pad = self.width.saturating_sub(2); }
                self.phase = Phase::Open(value);
            }
            Phase::Colon(value) => {
                if block(value, doc.values) {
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
            if self.pad != 0 || self.scan.is_some() || self.literal.is_some() || self.text.pending() {
                self.payload(doc, out)?;
            } else {
                // Never batch multiple wide ordered-key views in a single poll.
                let wide = matches!(self.phase, Phase::Open(Value::Object(id))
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
