//! L15b-3 §5.2. CSV and TSV input for yq.
use super::y_format::Doc;
use crate::cmd::jq_core::{ArrayId, Meter, QueryFail, TextId, Value, Values};
use crate::cmd::support::fmt_u64;
use crate::fiber::BYTE_CHUNK;
use crate::mem::{Budget, KBytes, KMap, KVec, MemError};
use crate::num::{next_utf8_recovery, parse_f64_strict};

#[derive(Default)]
struct Cursor {
    pos: usize,
    quoted: bool,
    started: bool,
}

enum Part<'a> {
    Data(&'a [u8], u32),
    Quote,
    Separator,
    End,
}

impl Cursor {
    // The sampler and decoder must agree on which separators are structural.
    fn next<'a>(&mut self, input: &'a [u8], delimiter: &[u8]) -> Part<'a> {
        let tail = input.get(self.pos..).unwrap_or_default();
        let Some(&byte) = tail.first() else { return Part::End };
        if byte == b'"' && (!self.started || self.quoted) {
            self.pos += 1;
            if self.quoted && tail.get(1) == Some(&b'"') {
                self.pos += 1;
                return Part::Data(b"\"", 1);
            }
            self.started = true;
            self.quoted = !self.quoted;
            return Part::Quote;
        }
        if !self.quoted {
            if byte == b'\n' || tail.starts_with(b"\r\n") {
                self.pos += 1 + usize::from(byte == b'\r');
                self.started = false;
                return Part::End;
            }
            if tail.starts_with(delimiter) {
                self.pos += delimiter.len();
                self.started = false;
                return Part::Separator;
            }
        }
        self.started = true;
        let (cp, width) = next_utf8_recovery(tail);
        self.pos += width;
        let bytes = if width == 1 && byte >= 128 { "�".as_bytes() } else { tail.get(..width).unwrap_or_default() };
        Part::Data(bytes, 1 + u32::from(cp > 0xffff))
    }
}

const CANDIDATES: [&[u8]; 3] = [b",", b"\t", b";"];

#[derive(Default)]
struct Sample {
    cursor: Cursor,
    separators: usize,
    rows: usize,
    first: usize,
    matches: usize,
    index: usize,
    best: (usize, usize),
    selected: Option<&'static [u8]>,
}

impl Sample {
    // Up to ten nonempty records and 8 KiB per candidate. Prefer agreement
    // with the header width, then more columns, then candidate order.
    fn step(&mut self, input: &[u8], meter: &mut Meter) -> Result<Option<&'static [u8]>, QueryFail> {
        let Some(&delimiter) = CANDIDATES.get(self.index) else { return Ok(self.selected) };
        let cap = input.len().min(8192);
        let end = (self.cursor.pos + BYTE_CHUNK).min(cap);
        meter.charge(BYTE_CHUNK as u64)?;
        while self.cursor.pos < end && self.rows < 10 {
            let empty = !self.cursor.started && self.separators == 0;
            let part = self.cursor.next(input, delimiter);
            if matches!(part, Part::Separator) { self.separators += 1; }
            if matches!(part, Part::End) {
                if empty { continue; }
            } else if self.cursor.pos < input.len() {
                continue;
            }
            if self.rows == 0 { self.first = self.separators; }
            self.matches += usize::from(self.first == self.separators && self.first > 0);
            self.separators = 0;
            self.rows += 1;
        }
        if self.cursor.pos < cap && self.rows < 10 { return Ok(None); }
        let score = (self.matches, self.first.max(self.separators * usize::from(self.rows == 0)));
        let (best, selected) = if score > self.best {
            (score, Some(delimiter))
        } else {
            (self.best, self.selected)
        };
        *self = Self { best, selected, index: self.index + 1, ..Self::default() };
        Ok((self.index == CANDIDATES.len()).then_some(selected.unwrap_or(b",")))
    }
}

fn intern(doc: &mut Doc<'_>, bytes: &[u8], units: u64) -> Result<TextId, QueryFail> {
    doc.meter.string(units)?;
    doc.meter.charge((bytes.len() as u64).saturating_mul(3))?;
    Ok(doc.values.try_text(bytes, u32::try_from(units).map_err(|_| MemError::Overflow)?)?)
}

fn typed(doc: &mut Doc<'_>, bytes: &[u8], units: u64) -> Result<Value, QueryFail> {
    match bytes {
        b"" => return Ok(Value::Null),
        b"true" | b"TRUE" => return Ok(Value::Bool(true)),
        b"false" | b"FALSE" => return Ok(Value::Bool(false)),
        _ => {}
    }
    // Restrict the shared Number parser to decimal syntax and exact JS integers.
    doc.meter.charge(bytes.len() as u64)?;
    let number = bytes.trim_ascii();
    if matches!(number.first(), Some(b'-' | b'.' | b'0'..=b'9'))
        && !matches!(number.get(1), Some(b'x' | b'X' | b'b' | b'B' | b'o' | b'O')) {
        doc.meter.charge(number.len() as u64)?;
        if let Some(n) = parse_f64_strict(number) {
            if n.abs() < 9007199254740992.0 { return Ok(Value::Num(n)); }
        }
    }
    Ok(Value::Text(intern(doc, bytes, units)?))
}

// Reserve every literal name first, so a generated suffix never takes the
// name of a later column. Each retry advances one base's suffix permanently.
struct Headers {
    keys: KVec<TextId>,
    suffix: KMap<TextId, u64>,
    at: usize,
}

impl Headers {
    fn new(budget: &Budget) -> Self {
        Self { keys: KVec::new_in(budget), suffix: KMap::new_in(budget), at: 0 }
    }

    fn add(&mut self, key: TextId) -> Result<(), QueryFail> {
        self.suffix.try_insert(key, 0)?;
        self.keys.try_push(key)?;
        Ok(())
    }

    fn rename(&mut self, doc: &mut Doc<'_>, buf: &mut KBytes) -> Result<(), QueryFail> {
        doc.meter.charge(1)?;
        let key = self.keys.get_mut(self.at).ok_or(MemError::Overflow)?;
        let next = self.suffix.get_mut(key).ok_or(MemError::Overflow)?;
        let n = *next;
        *next = n.checked_add(1).ok_or(MemError::Overflow)?;
        if n != 0 {
            let mut digits = [0; 20];
            let tail = fmt_u64(n, &mut digits);
            let units = doc.values.units(*key) as u64 + 1 + tail.len() as u64;
            doc.meter.string(units)?;
            let base = doc.values.text(*key);
            doc.meter.charge((base.len() + 1 + tail.len()) as u64)?;
            buf.clear();
            buf.try_extend_from_slice(base)?;
            buf.try_push(b'_')?;
            buf.try_extend_from_slice(tail)?;
            let name = intern(doc, buf, units)?;
            buf.clear();
            if self.suffix.contains_key(&name) { return Ok(()); }
            self.suffix.try_insert(name, 1)?;
            *key = name;
        }
        self.at += 1;
        Ok(())
    }
}

fn push(doc: &mut Doc<'_>, id: ArrayId, value: Value) -> Result<(), QueryFail> {
    doc.meter.member(true, doc.values.array(id).len())?;
    Ok(doc.values.try_push(id, value)?)
}

fn set(doc: &mut Doc<'_>, row: Value, key: TextId, value: Value) -> Result<(), QueryFail> {
    let Value::Object(id) = row else { return Err(MemError::Overflow.into()) };
    doc.meter.member(false, doc.values.object_len(id))?;
    Ok(doc.values.try_set(id, key, value)?)
}

#[derive(Default)]
struct Record {
    row: Option<Value>,
    extra: Option<ArrayId>,
    column: usize,
}

impl Record {
    fn append(&mut self, doc: &mut Doc<'_>, headers: &Headers, value: Value) -> Result<(), QueryFail> {
        let row = self.row.ok_or(MemError::Overflow)?;
        if let Value::Array(id) = row {
            push(doc, id, value)?;
        } else if let Some(&key) = headers.keys.get(self.column) {
            set(doc, row, key, value)?;
        } else {
            let id = match self.extra {
                Some(id) => id,
                None => {
                    doc.meter.depth(3)?;
                    let key = intern(doc, b"__parsed_extra", 14)?;
                    let id = doc.values.try_array()?;
                    set(doc, row, key, Value::Array(id))?;
                    self.extra = Some(id);
                    id
                }
            };
            push(doc, id, value)?;
        }
        self.column += 1;
        Ok(())
    }
}
