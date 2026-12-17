//! Text sink for rg. R5 owns the input, match counters and output across polls.
use super::rg_args::Options;
use crate::cmd::{support, CmdCtx, CmdPoll};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::mem::KChunks;

/// Set names and numbers for multiple files or directory searches, numbers alone for stdin.
pub struct File<'a> {
    pub opts: &'a Options,
    pub path: &'a [u8],
    pub input: &'a [u8],
    pub names: bool,
    pub numbers: bool,
}

impl File<'_> {
    fn prefix(&self) -> &[u8] {
        let f = &self.opts.flags;
        if self.names && !f.no_filename && !f.heading { self.path } else { b"" }
    }

    fn heading(&self, first: bool) -> &[u8] {
        let f = &self.opts.flags;
        if first && f.heading && !f.no_filename { self.path } else { b"" }
    }
}

/// Retain only offsets. Even a long path, separator or body can span fuel slices.
#[derive(Default)]
struct Row {
    part: usize,
    offset: usize,
}

impl Row {
    fn write(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks, parts: &[&[u8]]) -> Result<bool, Fail> {
        while let Some(part) = parts.get(self.part) {
            if self.offset == part.len() {
                self.part += 1;
                self.offset = 0;
                continue;
            }
            if ctx.should_yield() { return Ok(false); }
            ctx.charge_work(1)?;
            let end = self.offset.saturating_add(BYTE_CHUNK).min(part.len());
            let bytes = part.get(self.offset..end).ok_or(Fail::Output)?;
            support::check_out_len(ctx, "rg", out.len().saturating_add(bytes.len() as u64))?;
            out.try_append(bytes)?;
            self.offset = end;
        }
        self.part = 0;
        Ok(true)
    }
}

fn suffix<'a>(part: &[u8], sep: &'a [u8]) -> &'a [u8] {
    if part.is_empty() { b"" } else { sep }
}

/// One instance per input. Retry a yielding operation with identical arguments.
#[derive(Default)]
pub struct Lines {
    row: Row,
    last: u64,
    through: u64,
    before: Option<Before>,
    occurrence: usize,
    base: Position,
    column: Position,
}

impl Lines {
    /// Finish with the totals before -m truncation. Done(0) contributes a hit to R5.
    /// For --files call this directly for each candidate, without opening it.
    pub fn finish(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks, file: &File<'_>,
        lines: u64, matches: u64) -> Result<CmdPoll, Fail> {
        if ctx.should_yield() { return Ok(CmdPoll::Yield); }
        ctx.charge_work(1)?;
        let f = &file.opts.flags;
        let names = f.files || f.files_with_matches || f.files_without_match;
        let hit = if names {
            f.files || (f.files_with_matches && lines != 0) || (f.files_without_match && lines == 0)
        } else { lines != 0 };
        let done = CmdPoll::Done(i32::from(!hit));
        if f.quiet { return Ok(done); }
        let written = if names && hit {
            self.row.write(ctx, out, &[file.path, if f.null { b"\0" } else { b"\n" }])?
        } else if !names && (f.count || f.count_matches) && (hit || f.include_zero) {
            let count = if f.count_matches && !f.invert { matches } else { lines };
            let mut buf = [0; 20];
            let heading = file.heading(hit);
            let path = file.prefix();
            self.row.write(ctx, out, &[heading, suffix(heading, b"\n"), path, suffix(path, b":"),
                support::fmt_u64(count, &mut buf), b"\n"])?
        } else { true };
        Ok(if written { done } else { CmdPoll::Yield })
    }
}

/// Supply each line without LF. Spans are relative to text. A selected line carries
/// its one-based hit ordinal (including inverted selections), a miss carries None.
pub struct Line<'a> {
    pub number: u64,
    pub base: usize,
    pub text: &'a [u8],
    pub hit: Option<u64>,
    pub spans: &'a [crate::regex::Span],
    /// R2 expansion, one whole line or one element per occurrence with -o.
    pub rendered: &'a [crate::mem::KBytes],
}

/// The oracle displays both -b and --column in UTF-16 units even for non-ASCII input.
/// Walk forward once per cursor, keeping complete scalars together at fuel boundaries.
#[derive(Default)]
struct Position {
    byte: usize,
    units: u64,
}

impl Position {
    fn advance(&mut self, ctx: &mut CmdCtx<'_>, data: &[u8], target: usize) -> Result<bool, Fail> {
        while self.byte < target {
            if ctx.should_yield() { return Ok(false); }
            ctx.charge_work(1)?;
            let rest = data.get(self.byte..target).ok_or(Fail::Input)?;
            let mut n = rest.len().min(BYTE_CHUNK);
            for _ in 0..3 {
                if !matches!(rest.get(n), Some(0x80..=0xbf)) { break; }
                n = n.saturating_sub(1);
            }
            self.units += support::utf8::utf16_len(rest.get(..n).ok_or(Fail::Input)?);
            self.byte += n;
        }
        Ok(true)
    }
}

impl Lines {
    fn emit(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks, file: &File<'_>,
        number: u64, body: &[u8], matched: bool, context: bool) -> Result<bool, Fail> {
        let f = &file.opts.flags;
        let columns = f.column || f.vimgrep;
        let sep = if matched { b":" } else { b"-" };
        let heading = file.heading(self.last == 0);
        let gap = context && self.last != 0 && number > self.last.saturating_add(1);
        let path = file.prefix();
        let (mut a, mut b, mut c) = ([0; 20], [0; 20], [0; 20]);
        let offset: &[u8] = if f.byte_offset && !context {
            support::fmt_u64(self.base.units.saturating_add(self.column.units), &mut a)
        } else { b"" };
        let num: &[u8] = if f.line_number.unwrap_or(file.numbers || columns) {
            support::fmt_u64(number, &mut b)
        } else { b"" };
        let col: &[u8] = if matched && columns && (!context || (f.only_matching && !f.passthru)) {
            support::fmt_u64(self.column.units.saturating_add(1), &mut c)
        } else { b"" };
        if !self.row.write(ctx, out, &[
            heading, suffix(heading, b"\n"),
            if gap { file.opts.separator() } else { b"" }, if gap { b"\n" } else { b"" },
            path, suffix(path, sep), offset, suffix(offset, sep), num, suffix(num, sep),
            col, suffix(col, sep), body, b"\n",
        ])? { return Ok(false); }
        self.last = number;
        Ok(true)
    }

    fn occurrences(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks, file: &File<'_>,
        line: &Line<'_>, context: bool) -> Result<bool, Fail> {
        let f = &file.opts.flags;
        let only = f.only_matching && !f.passthru;
        let repeated = only || (f.vimgrep && !context);
        if f.byte_offset && !context && !self.base.advance(ctx, file.input, line.base)? {
            return Ok(false);
        }
        loop {
            let span = line.spans.get(self.occurrence).filter(|_| !f.invert);
            if repeated && span.is_none() { break; }
            let at = span.map_or(0, |s| s.start);
            if (f.byte_offset || f.column || f.vimgrep) && (!context || only)
                && !self.column.advance(ctx, line.text, at)? { return Ok(false); }
            let mut body = line.text;
            if only {
                let s = span.ok_or(Fail::Input)?;
                body = body.get(s.start..s.end).ok_or(Fail::Input)?;
            }
            if only || (!context && !f.vimgrep) {
                if let Some(rendered) = line.rendered.get(self.occurrence) { body = rendered; }
            }
            if !self.emit(ctx, out, file, line.number, body, true, context)? { return Ok(false); }
            if !repeated { break; }
            self.occurrence += 1;
        }
        self.occurrence = 0;
        self.column = Position::default();
        Ok(true)
    }
}

/// Locate leading context in the retained input instead of staging a ring of lines.
/// Stop at the last emitted row even when -B exceeds the entire input.
struct Before {
    number: u64,
    target: u64,
    start: usize,
    end: usize,
    seeking: bool,
}

impl Before {
    fn locate(&mut self, ctx: &mut CmdCtx<'_>, input: &[u8]) -> Result<bool, Fail> {
        while self.seeking {
            if ctx.should_yield() { return Ok(false); }
            ctx.charge_work(1)?;
            let low = self.start.saturating_sub(BYTE_CHUNK);
            let bytes = input.get(low..self.start).ok_or(Fail::Input)?;
            for &b in bytes.iter().rev() {
                if b == b'\n' {
                    if self.number == self.target {
                        self.seeking = false;
                        break;
                    }
                    self.number = self.number.saturating_sub(1);
                }
                self.start -= 1;
            }
            if self.start == 0 { self.seeking = false; }
            self.end = self.start;
        }
        Ok(true)
    }
}

impl Lines {
    fn leading(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks, file: &File<'_>,
        line: &Line<'_>, count: u64) -> Result<bool, Fail> {
        let target = line.number.saturating_sub(count).max(self.last.saturating_add(1));
        if target >= line.number { return Ok(true); }
        let mut cursor = self.before.take().unwrap_or(Before {
            number: line.number, target, start: line.base, end: line.base, seeking: true,
        });
        if cursor.locate(ctx, file.input)? {
            while cursor.number < line.number {
                if ctx.should_yield() { break; }
                ctx.charge_work(1)?;
                let stop = cursor.end.saturating_add(BYTE_CHUNK).min(line.base);
                let bytes = file.input.get(cursor.end..stop).ok_or(Fail::Input)?;
                let Some(n) = bytes.iter().position(|&b| b == b'\n') else {
                    if stop == line.base { return Err(Fail::Input); }
                    cursor.end = stop;
                    continue;
                };
                cursor.end += n;
                let text = file.input.get(cursor.start..cursor.end).ok_or(Fail::Input)?;
                if !self.emit(ctx, out, file, cursor.number, text, false, true)? { break; }
                cursor.number += 1;
                cursor.start = cursor.end + 1;
                cursor.end = cursor.start;
            }
            if cursor.number == line.number { return Ok(true); }
        }
        self.before = Some(cursor);
        Ok(false)
    }

    /// Feed lines in order including misses. Done means the caller can advance.
    /// Count and file modes only need finish. The first hit unlocks --passthru.
    pub fn poll_line(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks,
        file: &File<'_>, line: &Line<'_>) -> Result<CmdPoll, Fail> {
        if ctx.should_yield() { return Ok(CmdPoll::Yield); }
        ctx.charge_work(1)?;
        let f = &file.opts.flags;
        if f.quiet || f.files || f.files_with_matches || f.files_without_match || f.count || f.count_matches {
            return Ok(CmdPoll::Done(0));
        }
        if line.spans.len() as u64 > ctx.limits().vals[crate::limits::I_ARRAY_ELEMENTS] {
            return Err(Fail::Elements);
        }
        let hit = line.hit.is_some_and(|n| f.passthru || !matches!(f.max_count, Some(m) if m > 0 && n > m));
        let context = f.passthru || f.before != 0 || f.after != 0;
        // A later hit inside -A keeps the context dash but extends the window.
        let trailing = if f.passthru { !hit && self.last != 0 } else { line.number <= self.through };
        if trailing {
            if !self.emit(ctx, out, file, line.number, line.text, false, true)? {
                return Ok(CmdPoll::Yield);
            }
        } else if hit {
            let before = if f.passthru { u64::MAX } else { f.before };
            if !self.leading(ctx, out, file, line, before)?
                || !self.occurrences(ctx, out, file, line, context)? {
                return Ok(CmdPoll::Yield);
            }
        }
        if hit { self.through = line.number.saturating_add(f.after); }
        Ok(CmdPoll::Done(0))
    }
}
