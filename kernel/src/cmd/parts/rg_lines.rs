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
