use super::support::{
    self,
    lines::{LineOut, LineScan, LineStep},
    tabs::{next_stop, parse_tab_list},
    Dash, Inputs,
};
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome};
use crate::mem::TryClone;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "unexpand", kind: CommandKind::Standard, flags: &["-t", "-a"], start }];

const HELP: &str = "unexpand - convert spaces to tabs\n\nUsage: unexpand [OPTION]... [FILE]...\n\nDescription:\n  Convert blanks in each FILE to TABs, writing to standard output. If no FILE is specified, standard input is read.\n\nOptions:\n  -t N        Use N spaces per tab (default: 8)\n  -t LIST     Use comma-separated list of tab stops\n  -a          Convert all sequences of blanks (not just leading)\n\nExamples:\n  unexpand file.txt           # Convert leading spaces to tabs\n  unexpand -a file.txt        # Convert all space sequences\n  unexpand -t 4 file.txt      # Use 4-space tabs\n";

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let mut stops = KVec::new_in(ctx.live_budget());
    stops.try_push(8u64)?;
    let (mut all, mut after_dd) = (false, false);
    let mut operands = KVec::new_in(ctx.live_budget());
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if after_dd || w == b"-" || !w.starts_with(b"-") {
            operands.try_push(arg.try_clone()?)?;
        } else if w == b"--" {
            after_dd = true;
        } else if w == b"--all" || w == b"-a" {
            all = true;
        } else if w.starts_with(b"--") {
            return support::unknown_option(ctx, "unexpand", w);
        } else if w == b"-t" || w.starts_with(b"-t") {
            let val: &[u8] = if w.len() > 2 {
                w.get(2..).unwrap_or(b"")
            } else if let Some(next) = args.get(i.saturating_add(1)) {
                i = i.saturating_add(1);
                next.as_slice()
            } else {
                return support::unknown_option(ctx, "unexpand", b"-t");
            };
            match parse_tab_list(ctx, "unexpand", val)? {
                Ok(s) => stops = s,
                Err(poll) => return Ok(poll),
            }
        } else {
            return support::unknown_option(ctx, "unexpand", w);
        }
        i = i.saturating_add(1);
    }
    let inputs = Inputs::new(ctx, "unexpand", operands, Dash::Path)?;
    let b = ctx.live_budget().clone();
    let mut frame = UnexpandFrame { inputs, stops, all, lines: LineScan::new(ctx.live_budget()), phase: Phase::Acquire, out_buf: KChunks::new_in(&b), written: 0 };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

enum Phase { Acquire, Process, Flush }

struct UnexpandFrame {
    inputs: Inputs, stops: KVec<u64>, all: bool,
    lines: LineScan, phase: Phase, out_buf: KChunks, written: u64,
}

fn flush_run(ctx: &CmdCtx<'_>, out: &mut KChunks, stops: &[u64], col: &mut u64, run: u64) -> Result<(), Fail> {
    let target = col.saturating_add(run);
    support::check_out_len(ctx, "unexpand", out.len().saturating_add(target.saturating_sub(*col)))?;
    loop {
        let ns = next_stop(stops, *col);
        if ns > target { break; }
        out.try_append(b"\t")?;
        *col = ns;
    }
    for _ in *col..target { out.try_append(b" ")?; }
    *col = target;
    Ok(())
}

fn unexpand_line(ctx: &CmdCtx<'_>, out: &mut KChunks, line: &[u8], newline: bool, stops: &[u64], all: bool) -> Result<(), Fail> {
    let (mut col, mut leading, mut run, mut pos) = (0u64, true, 0u64, 0usize);
    while pos < line.len() {
        match line.get(pos) {
            Some(b' ') => {
                if all || leading { run = run.saturating_add(1); } else { out.try_append(b" ")?; col = col.saturating_add(1); }
                pos = pos.saturating_add(1);
            }
            Some(&b) => {
                if run > 0 { flush_run(ctx, out, stops, &mut col, run)?; run = 0; }
                match b {
                    b'\t' => { out.try_append(b"\t")?; col = next_stop(stops, col); pos = pos.saturating_add(1); }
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
            None => break,
        }
    }
    if run > 0 { flush_run(ctx, out, stops, &mut col, run)?; }
    if newline { out.try_append(b"\n")?; }
    Ok(())
}

impl CmdFrame for UnexpandFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if matches!(self.phase, Phase::Acquire) {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            if let Some((idx, code)) = self.inputs.first_failed() {
                let op = self.inputs.operands().get(idx).map_or(b"".as_slice(), KBytes::as_slice);
                return support::input_error(ctx, "unexpand", op, code);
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
                        unexpand_line(ctx, &mut self.out_buf, text.as_slice(), newline, self.stops.as_slice(), self.all)?;
                        support::check_out_len(ctx, "unexpand", self.out_buf.len())?;
                    }
                }
            }
            support::check_out_len(ctx, "unexpand", self.out_buf.len())?;
            self.phase = Phase::Flush;
        }
        if matches!(support::flush_chunks(ctx, &self.out_buf, &mut self.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
        Ok(CmdPoll::Done(0))
    }
}
