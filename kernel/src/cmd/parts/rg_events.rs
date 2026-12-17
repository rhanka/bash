//! L16d S6. R5 owns counters and retains the input and spans across yields.
use crate::cmd::{support, CmdCtx};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::limits::I_ARRAY_ELEMENTS;
use crate::mem::KChunks;
use crate::regex::{decode_scalar, Span, RAW_BYTE_BASE};

#[derive(Default, Clone, Copy)]
pub struct Stats {
    pub searches: u64,
    pub files_matched: u64,
    pub bytes_searched: u64,
    // Both reported counts use the selected mode's count, even for --count-matches.
    pub matches: u64,
}

struct Sink<'a, 'b> {
    ctx: &'a CmdCtx<'b>,
    out: &'a mut KChunks,
}

// The sandbox virtual clock does not advance during search.
const TIME: &[u8] = br#"{"secs":0,"nanos":0,"human":"0s"}"#;

impl Sink<'_, '_> {
    fn put(&mut self, bytes: &[u8]) -> Result<(), Fail> {
        support::check_out_len(self.ctx, "rg", self.out.len().saturating_add(bytes.len() as u64))?;
        self.out.try_append(bytes)?;
        Ok(())
    }

    fn number(&mut self, n: u64) -> Result<(), Fail> {
        self.put(support::fmt_u64(n, &mut [0; 20]))
    }

    fn stats(&mut self, s: Stats, json: bool) -> Result<(), Fail> {
        if json {
            self.put(br#","stats":{"elapsed":"#)?;
            self.put(TIME)?;
            self.put(br#","searches":"#)?;
            self.number(s.searches)?;
            self.put(br#","searches_with_match":"#)?;
            self.number(s.files_matched)?;
            self.put(br#","bytes_searched":"#)?;
            self.number(s.bytes_searched)?;
            self.put(br#","bytes_printed":0,"matched_lines":"#)?;
            self.number(s.matches)?;
            self.put(br#","matches":"#)?;
            self.number(s.matches)?;
            self.put(b"}}}\n")
        } else {
            self.put(b"\n")?;
            self.number(s.matches)?;
            self.put(b" matches\n")?;
            self.number(s.matches)?;
            self.put(b" matched lines\n")?;
            self.number(s.files_matched)?;
            self.put(b" files contained matches\n")?;
            self.number(s.searches)?;
            self.put(b" files searched\n")?;
            self.number(s.bytes_searched)?;
            self.put(b" bytes searched\n")
        }
    }
}

// Stop at a scalar boundary, even when a window ends in a continuation byte.
fn window(bytes: &[u8]) -> &[u8] {
    if bytes.len() <= BYTE_CHUNK { return bytes; }
    let mut end = BYTE_CHUNK;
    for _ in 0..3 {
        if !bytes.get(end).is_some_and(|b| b & 0xc0 == 0x80) { break; }
        end -= 1;
    }
    bytes.get(..end).unwrap_or_default()
}

impl Sink<'_, '_> {
    // Copy runs between escapes directly into the bounded output.
    fn escape(&mut self, bytes: &[u8]) -> Result<(), Fail> {
        let (mut start, mut pos) = (0, 0);
        while pos < bytes.len() {
            let (cp, len) = decode_scalar(bytes, pos);
            let control;
            let escaped: &[u8] = match cp {
                8 => b"\\b", 9 => b"\\t", 10 => b"\\n", 12 => b"\\f", 13 => b"\\r",
                34 => b"\\\"", 92 => b"\\\\",
                0..=31 => {
                    let lo = (cp & 15) as u8;
                    control = [b'\\', b'u', b'0', b'0', b'0' + (cp >> 4) as u8,
                        if lo < 10 { b'0' + lo } else { b'a' + lo - 10 }];
                    &control
                }
                RAW_BYTE_BASE.. => "�".as_bytes(),
                _ => { pos += len; continue; }
            };
            self.put(bytes.get(start..pos).ok_or(Fail::Arguments)?)?;
            self.put(escaped)?;
            pos += len;
            start = pos;
        }
        self.put(bytes.get(start..).ok_or(Fail::Arguments)?)
    }
}

/// Half-open spans use the same byte coordinates as base. Text excludes LF.
/// For a single line with line-relative spans, pass base = 0.
#[derive(Clone, Copy)]
pub struct Line<'a> {
    pub text: &'a [u8],
    pub number: u64,
    pub base: usize,
    pub absolute_offset: u64,
    pub spans: &'a [Span],
    pub continued: bool,
}

impl Line<'_> {
    /// A crossing span belongs to its first line for -o. JSON reports only
    /// complete line-local matches, even when the file counters include more.
    fn local(&self) -> &[Span] {
        match self.spans.split_last() {
            Some((last, rest)) if last.end > self.base.saturating_add(self.text.len()) => rest,
            _ => self.spans,
        }
    }
}

pub enum Next<'a> { Yield, Line(Line<'a>), Done }

/// Single pass over a file and its ordered nonoverlapping R2 matches. No line
/// index or per-line allocation. R4 can use unmatched rows for context.
#[derive(Default)]
pub struct Projection {
    base: usize,
    pos: usize,
    number: u64,
    units: u64,
    offset: u64,
    first: usize,
    next: usize,
}

impl Projection {
    pub fn poll<'a>(&mut self, ctx: &mut CmdCtx<'_>, input: &'a [u8], spans: &'a [Span])
        -> Result<Next<'a>, Fail>
    {
        if spans.len() as u64 > ctx.limits().vals[I_ARRAY_ELEMENTS] { return Err(Fail::Elements); }
        while !ctx.should_yield() {
            ctx.charge_work(1)?;
            if self.base >= input.len() { return Ok(Next::Done); }
            let part = window(input.get(self.pos..).ok_or(Fail::Arguments)?);
            let line = part.split(|&b| b == b'\n').next().ok_or(Fail::Arguments)?;
            self.pos += line.len();
            self.units += support::utf8::utf16_len(line);
            if line.len() == part.len() && self.pos < input.len() { continue; }

            let previous = self.next.checked_sub(1).and_then(|i| spans.get(i));
            if let Some(span) = spans.get(self.next) {
                if span.start > span.end || span.end > input.len()
                    || previous.is_some_and(|p| p.end > span.start) { return Err(Fail::Arguments); }
                if span.start <= self.pos {
                    self.next += 1;
                    continue;
                }
            }
            self.number += 1;
            let row = Line {
                text: input.get(self.base..self.pos).ok_or(Fail::Arguments)?,
                number: self.number, base: self.base, absolute_offset: self.offset,
                spans: spans.get(self.first..self.next).ok_or(Fail::Arguments)?,
                continued: self.first.checked_sub(1).and_then(|i| spans.get(i))
                    .is_some_and(|p| p.end > self.base),
            };
            self.first = self.next;
            self.pos += usize::from(self.pos < input.len());
            self.base = self.pos;
            self.offset = self.units + 1;
            self.units = self.offset;
            return Ok(Next::Line(row));
        }
        Ok(Next::Yield)
    }
}

#[derive(Clone, Copy)]
pub enum Event<'a> { Begin, Match(Line<'a>), End(Stats), Summary(Stats), Stats(Stats) }

#[derive(Default)]
enum Phase { #[default] Start, Path, Text, Gap, Match }

#[derive(Default)]
pub struct Events {
    phase: Phase,
    pos: usize,
    index: usize,
    units: u64,
    start: u64,
}

impl Events {
    /// Reuse the same path, event and output until true. Emit Begin and End
    /// for hits only, and a Summary even when all searches miss.
    pub fn poll(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks, path: &[u8], event: Event<'_>)
        -> Result<bool, Fail>
    {
        loop {
            if ctx.should_yield() { return Ok(false); }
            ctx.charge_work(1)?;
            let mut sink = Sink { ctx, out };
            match self.phase {
                Phase::Start => {
                    let kind: &[u8] = match event {
                        Event::Stats(s) => { sink.stats(s, false)?; return Ok(true); }
                        Event::Summary(s) => {
                            sink.put(br#"{"type":"summary","data":{"elapsed_total":"#)?;
                            sink.put(TIME)?;
                            sink.stats(s, true)?;
                            return Ok(true);
                        }
                        Event::Begin => b"begin",
                        Event::End(_) => b"end",
                        Event::Match(row) => {
                            if row.spans.len() as u64 > ctx.limits().vals[I_ARRAY_ELEMENTS] {
                                return Err(Fail::Elements);
                            }
                            if row.local().is_empty() { return Ok(true); }
                            b"match"
                        }
                    };
                    sink.put(br#"{"type":""#)?;
                    sink.put(kind)?;
                    sink.put(br#"","data":{"path":{"text":""#)?;
                    self.phase = Phase::Path;
                }
                Phase::Path => {
                    let part = window(path.get(self.pos..).ok_or(Fail::Arguments)?);
                    sink.escape(part)?;
                    self.pos += part.len();
                    if self.pos < path.len() { continue; }
                    self.pos = 0;
                    sink.put(br#""}"#)?;
                    match event {
                        Event::Begin => sink.put(b"}}\n")?,
                        Event::End(s) => {
                            sink.put(br#","binary_offset":null"#)?;
                            sink.stats(s, true)?;
                        }
                        Event::Match(_) => {
                            sink.put(br#","lines":{"text":""#)?;
                            self.phase = Phase::Text;
                            continue;
                        }
                        _ => return Err(Fail::Arguments),
                    }
                    break;
                }
                Phase::Text => {
                    let Event::Match(row) = event else { return Err(Fail::Arguments); };
                    let part = window(row.text.get(self.pos..).ok_or(Fail::Arguments)?);
                    sink.escape(part)?;
                    self.pos += part.len();
                    if self.pos < row.text.len() { continue; }
                    sink.put(br#"\n"},"line_number":"#)?;
                    sink.number(row.number)?;
                    sink.put(br#","absolute_offset":"#)?;
                    sink.number(row.absolute_offset)?;
                    sink.put(br#","submatches":["#)?;
                    self.pos = 0;
                    self.phase = Phase::Gap;
                }
                Phase::Gap | Phase::Match => {
                    let Event::Match(row) = event else { return Err(Fail::Arguments); };
                    let Some(span) = row.local().get(self.index) else {
                        sink.put(b"]}}\n")?;
                        break;
                    };
                    let gap = matches!(self.phase, Phase::Gap);
                    let until = if gap { span.start } else { span.end };
                    let stop = until.checked_sub(row.base).ok_or(Fail::Arguments)?;
                    let part = window(row.text.get(self.pos..stop).ok_or(Fail::Arguments)?);
                    if !gap { sink.escape(part)?; }
                    self.pos += part.len();
                    self.units += support::utf8::utf16_len(part);
                    if self.pos < stop { continue; }
                    if gap {
                        if self.index != 0 { sink.put(b",")?; }
                        sink.put(br#"{"match":{"text":""#)?;
                        self.start = self.units;
                        self.phase = Phase::Match;
                    } else {
                        sink.put(br#""},"start":"#)?;
                        sink.number(self.start)?;
                        sink.put(br#","end":"#)?;
                        sink.number(self.units)?;
                        sink.put(b"}")?;
                        self.index += 1;
                        self.phase = Phase::Gap;
                    }
                }
            }
        }
        *self = Self::default();
        Ok(true)
    }
}
