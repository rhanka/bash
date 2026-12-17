//! L15b-3 §5.3. Stage one CSV result in the caller's output chunks.
use super::y_format::Doc;
use crate::cmd::jq_core::{emit::put, json, value::scalar, Meter, QueryFail, TextId, Value};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::mem::{KChunks, KString, KVec};

fn delimiter(sep: Option<&[u8]>) -> &[u8] {
    let sep = sep.unwrap_or_default();
    sep.get(..scalar(sep, 0).1).unwrap_or(b",")
}

// A quote may be discovered at the very end of a long field. Scan first,
// then copy from the arena in pieces without buffering a second string.
#[derive(Default)]
struct Field {
    at: usize,
    copying: bool,
    quoted: bool,
}

impl Field {
    fn step(&mut self, bytes: &[u8], sep: &[u8], meter: &mut Meter, out: &mut KChunks)
        -> Result<bool, QueryFail>
    {
        let end = self.at.saturating_add(BYTE_CHUNK).min(bytes.len());
        meter.charge(end.saturating_sub(self.at) as u64)?;
        if !self.copying {
            while self.at < end {
                let tail = bytes.get(self.at..).unwrap_or_default();
                if matches!(tail.first(), Some(b'"' | b'\r' | b'\n')) || tail.starts_with(sep) {
                    self.quoted = true;
                    put(out, meter, b"\"")?;
                    break;
                }
                self.at += 1;
            }
            if self.quoted || self.at == bytes.len() {
                self.copying = true;
                self.at = 0;
            }
            return Ok(false);
        }

        let mut start = self.at;
        while self.at < end {
            let (cp, width) = scalar(bytes, self.at);
            let replacement: &[u8] = match cp {
                0x22 => b"\"\"",
                0xd800..=0xdfff => b"\xef\xbf\xbd",
                _ => {
                    self.at += width;
                    continue;
                }
            };
            put(out, meter, bytes.get(start..self.at).unwrap_or_default())?;
            put(out, meter, replacement)?;
            self.at += width;
            start = self.at;
        }
        put(out, meter, bytes.get(start..self.at).unwrap_or_default())?;
        if self.at < bytes.len() { return Ok(false); }
        if self.quoted { put(out, meter, b"\"")?; }
        Ok(true)
    }
}

fn unrecognized(doc: &mut Doc<'_>) -> QueryFail {
    let detail = b"Unable to serialize unrecognized input";
    if let Err(e) = doc.meter.charge(detail.len() as u64)
        .and_then(|_| doc.meter.string(detail.len() as u64)) {
        return e;
    }
    json::build(doc.values.budget(), |p| p.bytes(detail))
}

enum Phase {
    Row,
    Column,
    Cell(Value, Field),
    Done,
}

pub(crate) struct CsvWriter {
    root: Value,
    keys: KVec<TextId>,
    number: KString,
    phase: Phase,
    row: usize,
    column: usize,
    header: bool,
}

impl CsvWriter {
    pub(crate) fn new(root: Value, doc: &Doc<'_>) -> Self {
        let budget = doc.values.budget();
        Self { root, keys: KVec::new_in(budget), number: KString::new_in(budget),
            phase: Phase::Row, row: 0, column: 0, header: false }
    }

    // Reserve data cells including projected gaps. Header keys are views
    // of the first record, never a second set of data cells.
    fn begin(&mut self, row: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
        doc.csv_row()?;
        match row {
            Value::Object(id) if self.row == 0 => {
                let width = doc.values.object_len(id) as u64;
                doc.csv_cells(width)?;
                doc.meter.charge(width.saturating_mul(10))?;
                doc.values.keys_in_order(id, &mut self.keys, doc.meter)?;
                self.header = doc.options.csv_header && !self.keys.is_empty();
            }
            Value::Object(_) => doc.csv_cells(self.keys.len() as u64)?,
            Value::Array(id) => doc.csv_cells(doc.values.array(id).len() as u64)?,
            _ => return Err(unrecognized(doc)),
        }
        if self.row != 0 { put(out, doc.meter, b"\r\n")?; }
        self.phase = Phase::Column;
        Ok(())
    }
}

impl CsvWriter {
    fn next_cell(&mut self, row: Value, doc: &mut Doc<'_>, out: &mut KChunks)
        -> Result<(), QueryFail>
    {
        let value = match row {
            Value::Object(id) => self.keys.as_slice().get(self.column).map(|&key| {
                if self.header { Value::Text(key) }
                else { doc.values.object_get(id, key).unwrap_or(Value::Null) }
            }),
            Value::Array(id) => doc.values.array(id).get(self.column).copied(),
            _ => return Err(unrecognized(doc)),
        };
        if let Some(v) = value {
            if self.column != 0 { put(out, doc.meter, delimiter(doc.options.csv_delimiter))?; }
            if let Value::Num(n) = v {
                self.number.clear();
                crate::num::fmt_f64_js(n, &mut self.number)
                    .map_err(|e| QueryFail::Fail(Fail::Mem(e.into_mem_error())))?;
            }
            self.phase = Phase::Cell(v, Field::default());
        } else {
            self.column = 0;
            if self.header {
                self.header = false;
                put(out, doc.meter, b"\r\n")?;
            } else {
                self.row += 1;
                self.phase = Phase::Row;
            }
        }
        Ok(())
    }

    /// Keep the same document and staged output between polls. Drop both
    /// on cancellation. The frame supplies its fuel check via should_yield.
    pub(crate) fn poll(&mut self, doc: &mut Doc<'_>, out: &mut KChunks,
        mut should_yield: impl FnMut() -> bool) -> Result<bool, QueryFail>
    {
        for _ in 0..64 {
            if matches!(self.phase, Phase::Done) { return Ok(true); }
            if should_yield() { break; }
            doc.meter.charge(1)?;
            let row = match self.root {
                Value::Array(id) => doc.values.array(id).get(self.row).copied(),
                v => (self.row == 0).then_some(v),
            };
            let Some(row) = row else {
                if self.row != 0 && !doc.options.flags.join { put(out, doc.meter, b"\n")?; }
                self.phase = Phase::Done;
                return Ok(true);
            };
            match &mut self.phase {
                Phase::Row => self.begin(row, doc, out)?,
                Phase::Column => self.next_cell(row, doc, out)?,
                Phase::Cell(v, field) => {
                    let bytes: &[u8] = match *v {
                        Value::Null => b"",
                        Value::Bool(true) => b"true",
                        Value::Bool(false) => b"false",
                        Value::Text(id) => doc.values.text(id),
                        Value::Num(_) => self.number.as_str().as_bytes(),
                        _ => return Err(unrecognized(doc)),
                    };
                    if field.step(bytes, delimiter(doc.options.csv_delimiter), doc.meter, out)? {
                        self.column += 1;
                        self.phase = Phase::Column;
                    }
                }
                Phase::Done => return Ok(true),
            }
        }
        Ok(false)
    }
}

/// Y1 document interface for the INI/CSV dispatcher.
pub(crate) fn write(root: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
    let mut writer = CsvWriter::new(root, doc);
    while !writer.poll(doc, out, || false)? {}
    Ok(())
}
