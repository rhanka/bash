//! Line scanning over acquired inputs for leaf commands (lines split at `\n`).
use super::super::CmdCtx;
use super::Inputs;
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::mem::{Budget, KBytes};

const SCAN_STEP: usize = 16_384;

/// One input line, without its trailing `\n`. `newline` is false for a last line with no `\n`.
pub(crate) struct LineOut {
    pub operand: Option<usize>,
    pub text: KBytes,
    pub newline: bool,
}

pub(crate) enum LineStep {
    Line(LineOut),
    Yield,
    Done,
}

/// Resumable scanner yielding each input's lines in order. Lines never join across inputs.
pub(crate) struct LineScan {
    idx: usize,
    chunk: usize,
    off: usize,
    line: KBytes,
}

impl LineScan {
    pub(crate) fn new(budget: &Budget) -> Self {
        Self { idx: 0, chunk: 0, off: 0, line: KBytes::new_in(budget) }
    }

    fn take_line(&mut self, ctx: &CmdCtx<'_>, operand: Option<usize>, newline: bool) -> LineOut {
        let text = core::mem::replace(&mut self.line, KBytes::new_in(ctx.live_budget()));
        LineOut { operand, text, newline }
    }

    pub(crate) fn poll_line(&mut self, ctx: &mut CmdCtx<'_>, inputs: &Inputs) -> Result<LineStep, Fail> {
        loop {
            let Some(inp) = inputs.inputs().get(self.idx) else { return Ok(LineStep::Done) };
            let operand = inp.operand;
            let Some(chunk) = inp.data.chunks().nth(self.chunk) else {
                self.idx = self.idx.saturating_add(1);
                self.chunk = 0;
                self.off = 0;
                if !self.line.is_empty() {
                    return Ok(LineStep::Line(self.take_line(ctx, operand, false)));
                }
                continue;
            };
            if ctx.should_yield() { return Ok(LineStep::Yield) }
            let end = self.off.saturating_add(SCAN_STEP).min(chunk.len());
            let slice = chunk.get(self.off..end).unwrap_or(b"");
            ctx.charge_work((slice.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
            match slice.iter().position(|&b| b == b'\n') {
                Some(p) => {
                    self.line.try_extend_from_slice(slice.get(..p).unwrap_or(b""))?;
                    let next = self.off.saturating_add(p).saturating_add(1);
                    if next < chunk.len() { self.off = next; } else { self.chunk = self.chunk.saturating_add(1); self.off = 0; }
                    return Ok(LineStep::Line(self.take_line(ctx, operand, true)));
                }
                None => {
                    self.line.try_extend_from_slice(slice)?;
                    if end < chunk.len() { self.off = end; } else { self.chunk = self.chunk.saturating_add(1); self.off = 0; }
                }
            }
        }
    }
}
