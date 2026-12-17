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
        let bytes = if cp == 0xfffd { "�".as_bytes() } else { tail.get(..width).unwrap_or_default() };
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
