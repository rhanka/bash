use super::support::{
    self,
    lines::{LineOut, LineScan, LineStep},
    tabs::{next_stop, parse_tab_list},
    Dash, Inputs,
};
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome};
use crate::mem::TryClone;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "expand", kind: CommandKind::Standard, flags: &["-t", "-i"], start }];

const HELP: &str = "expand - convert tabs to spaces\n\nUsage: expand [OPTION]... [FILE]...\n\nDescription:\n  Convert TABs in each FILE to spaces, writing to standard output. If no FILE is specified, standard input is read.\n\nOptions:\n  -t N        Use N spaces per tab (default: 8)\n  -t LIST     Use comma-separated list of tab stops\n  -i          Only convert leading tabs on each line\n\nExamples:\n  expand file.txt             # Convert all tabs to 8 spaces\n  expand -t 4 file.txt        # Use 4-space tabs\n  expand -t 4,8,12 file.txt   # Custom tab stops\n";

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let mut stops = KVec::new_in(ctx.live_budget());
    stops.try_push(8u64)?;
    let (mut initial, mut after_dd) = (false, false);
    let mut operands = KVec::new_in(ctx.live_budget());
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if after_dd || w == b"-" || !w.starts_with(b"-") {
            operands.try_push(arg.try_clone()?)?;
        } else if w == b"--" {
            after_dd = true;
        } else if w == b"--initial" || w == b"-i" {
            initial = true;
        } else if w.starts_with(b"--") {
            return support::unknown_option(ctx, "expand", w);
        } else if w == b"-t" || w.starts_with(b"-t") {
            let val: &[u8] = if w.len() > 2 {
                w.get(2..).unwrap_or(b"")
            } else if let Some(next) = args.get(i.saturating_add(1)) {
                i = i.saturating_add(1);
                next.as_slice()
            } else {
                return support::unknown_option(ctx, "expand", b"-t");
            };
            match parse_tab_list(ctx, "expand", val)? {
                Ok(s) => stops = s,
                Err(poll) => return Ok(poll),
            }
        } else {
            return support::unknown_option(ctx, "expand", w);
        }
        i = i.saturating_add(1);
    }
    let inputs = Inputs::new(ctx, "expand", operands, Dash::Path)?;
    let b = ctx.live_budget().clone();
    let mut frame = ExpandFrame { inputs, stops, initial, lines: LineScan::new(ctx.live_budget()), phase: Phase::Acquire, out_buf: KChunks::new_in(&b), written: 0 };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

enum Phase { Acquire, Process, Flush }

struct ExpandFrame {
    inputs: Inputs, stops: KVec<u64>, initial: bool,
    lines: LineScan, phase: Phase, out_buf: KChunks, written: u64,
}

fn expand_line(ctx: &CmdCtx<'_>, out: &mut KChunks, line: &[u8], newline: bool, stops: &[u64], initial: bool) -> Result<(), Fail> {
    let (mut col, mut leading, mut pos) = (0u64, true, 0usize);
    while pos < line.len() {
        match line.get(pos) {
            Some(b'\t') => {
                if initial && !leading {
                    out.try_append(b"\t")?;
                    col = next_stop(stops, col);
                } else {
                    let ns = next_stop(stops, col);
                    support::check_out_len(ctx, "expand", out.len().saturating_add(ns.saturating_sub(col)))?;
                    for _ in col..ns { out.try_append(b" ")?; }
                    col = ns;
                }
                pos = pos.saturating_add(1);
            }
            _ => {
                let len = match line.get(pos..).and_then(|s| s.utf8_chunks().next()) {
                    Some(chunk) if !chunk.valid().is_empty() => chunk.valid().chars().next().map_or(1, char::len_utf8),
                    _ => 1,
                };
                out.try_append(line.get(pos..pos.saturating_add(len)).unwrap_or(b""))?;
                col = col.saturating_add(1);
                leading = false;
                pos = pos.saturating_add(len);
            }
        }
    }
    if newline { out.try_append(b"\n")?; }
    Ok(())
}

impl CmdFrame for ExpandFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if matches!(self.phase, Phase::Acquire) {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            if let Some((idx, code)) = self.inputs.first_failed() {
                let op = self.inputs.operands().get(idx).map_or(b"".as_slice(), KBytes::as_slice);
                return support::input_error(ctx, "expand", op, code);
            }
            self.phase = Phase::Process;
        }
        if matches!(self.phase, Phase::Process) {
            loop {
                match self.lines.poll_line(ctx, &self.inputs)? {
                    LineStep::Yield => return Ok(CmdPoll::Yield),
                    LineStep::Done => break,
                    LineStep::Line(out) => {
                        let LineOut { text, newline, .. } = out;
                        expand_line(ctx, &mut self.out_buf, text.as_slice(), newline, self.stops.as_slice(), self.initial)?;
                        support::check_out_len(ctx, "expand", self.out_buf.len())?;
                    }
                }
            }
            support::check_out_len(ctx, "expand", self.out_buf.len())?;
            self.phase = Phase::Flush;
        }
        if matches!(support::flush_chunks(ctx, &self.out_buf, &mut self.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
        Ok(CmdPoll::Done(0))
    }
}
