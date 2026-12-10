use super::support::{
    self,
    lines::{LineOut, LineScan, LineStep},
    Dash, Inputs,
};
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome};
use crate::mem::TryClone;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "fold", kind: CommandKind::Standard, flags: &["-w", "-s", "-b"], start }];

const HELP: &str = "fold - wrap each input line to fit in specified width\n\nUsage: fold [OPTION]... [FILE]...\n\nDescription:\n  Wrap input lines in each FILE, writing to standard output. If no FILE is specified, standard input is read.\n\nOptions:\n  -w WIDTH    Use WIDTH columns instead of 80\n  -s          Break at spaces\n  -b          Count bytes rather than columns\n\nExamples:\n  fold -w 40 file.txt           # Wrap at 40 columns\n  fold -sw 40 file.txt          # Word wrap at 40 columns\n  echo 'long line' | fold -w 5  # Force wrap at 5\n";

fn number_error(ctx: &mut CmdCtx<'_>, val: &[u8]) -> Result<CmdPoll, Fail> {
    let mut text = KBytes::new_in(ctx.live_budget());
    text.try_extend_from_slice(b"invalid number of columns: '")?;
    text.try_extend_from_slice(val)?;
    text.try_push(b'\'')?;
    support::usage_error(ctx, "fold", &text, 1)
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (mut width, mut breaks, mut bytes_mode, mut after_dd) = (80u64, false, false, false);
    let mut operands = KVec::new_in(ctx.live_budget());
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if after_dd || w == b"-" || !w.starts_with(b"-") {
            operands.try_push(arg.try_clone()?)?;
        } else if w == b"--" {
            after_dd = true;
        } else if w.starts_with(b"--") {
            return support::unknown_option(ctx, "fold", w);
        } else {
            let mut p = 1usize;
            while let Some(&c) = w.get(p) {
                match c {
                    b's' => breaks = true,
                    b'b' => bytes_mode = true,
                    b'w' => {
                        let val: &[u8] = if p.saturating_add(1) < w.len() {
                            w.get(p.saturating_add(1)..).unwrap_or(b"")
                        } else if let Some(next) = args.get(i.saturating_add(1)) {
                            i = i.saturating_add(1);
                            next.as_slice()
                        } else {
                            return support::unknown_option(ctx, "fold", b"-w");
                        };
                        match support::parse_js_int(val) {
                            Some(v) if v > 0 => width = v as u64,
                            _ => return number_error(ctx, val),
                        }
                        break;
                    }
                    _ => return support::unknown_option(ctx, "fold", w),
                }
                p = p.saturating_add(1);
            }
        }
        i = i.saturating_add(1);
    }
    let inputs = Inputs::new(ctx, "fold", operands, Dash::Path)?;
    let b = ctx.live_budget().clone();
    let mut frame = FoldFrame { inputs, width, breaks, bytes_mode, lines: LineScan::new(ctx.live_budget()), phase: Phase::Acquire, out_buf: KChunks::new_in(&b), written: 0 };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

enum Phase { Acquire, Process, Flush }

struct FoldFrame {
    inputs: Inputs, width: u64, breaks: bool, bytes_mode: bool,
    lines: LineScan, phase: Phase, out_buf: KChunks, written: u64,
}

fn unit_len(line: &[u8], pos: usize, byte_mode: bool) -> usize {
    if byte_mode { return 1; }
    match line.get(pos..).and_then(|s| s.utf8_chunks().next()) {
        Some(chunk) if !chunk.valid().is_empty() => chunk.valid().chars().next().map_or(1, char::len_utf8),
        _ => 1,
    }
}

fn unit_width(line: &[u8], pos: usize, byte_mode: bool, col: u64) -> u64 {
    if line.get(pos) == Some(&b'\t') && !byte_mode { 8 - (col % 8) } else { 1 }
}

fn seg_width(seg: &[u8], byte_mode: bool) -> u64 {
    let (mut col, mut pos) = (0u64, 0usize);
    while pos < seg.len() {
        col = col.saturating_add(unit_width(seg, pos, byte_mode, col));
        pos = pos.saturating_add(unit_len(seg, pos, byte_mode));
    }
    col
}

fn fold_line(out: &mut KChunks, line: &[u8], newline: bool, width: u64, breaks: bool, byte_mode: bool) -> Result<(), Fail> {
    if !breaks {
        let (mut col, mut pos) = (0u64, 0usize);
        while pos < line.len() {
            let len = unit_len(line, pos, byte_mode);
            let unit = line.get(pos..pos.saturating_add(len)).unwrap_or(b"");
            let mut uw = unit_width(line, pos, byte_mode, col);
            if col > 0 && col.saturating_add(uw) > width {
                out.try_append(b"\n")?;
                col = 0;
                uw = unit_width(line, pos, byte_mode, col);
            }
            out.try_append(unit)?;
            col = col.saturating_add(uw);
            pos = pos.saturating_add(len);
        }
    } else {
        let budget = out.budget().clone();
        let (mut seg, mut col, mut last_break, mut pos) = (KBytes::new_in(&budget), 0u64, None::<usize>, 0usize);
        while pos < line.len() {
            let len = unit_len(line, pos, byte_mode);
            let unit = line.get(pos..pos.saturating_add(len)).unwrap_or(b"");
            let uw = unit_width(line, pos, byte_mode, col);
            if col > 0 && col.saturating_add(uw) > width {
                match last_break {
                    Some(p) => {
                        out.try_append(seg.get(..p.saturating_add(1)).unwrap_or(b""))?;
                        let mut rest = KBytes::new_in(seg.budget());
                        rest.try_extend_from_slice(seg.get(p.saturating_add(1)..).unwrap_or(b""))?;
                        seg = rest;
                    }
                    None => { out.try_append(seg.as_slice())?; seg.clear(); }
                }
                out.try_append(b"\n")?;
                col = seg_width(seg.as_slice(), byte_mode);
                last_break = None;
                seg.try_extend_from_slice(unit)?;
                col = col.saturating_add(unit_width(line, pos, byte_mode, col));
            } else {
                if line.get(pos) == Some(&b' ') { last_break = Some(seg.len()); }
                seg.try_extend_from_slice(unit)?;
                col = col.saturating_add(uw);
            }
            pos = pos.saturating_add(len);
        }
        out.try_append(seg.as_slice())?;
    }
    if newline { out.try_append(b"\n")?; }
    Ok(())
}

impl CmdFrame for FoldFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if matches!(self.phase, Phase::Acquire) {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            if let Some((idx, code)) = self.inputs.first_failed() {
                let op = self.inputs.operands().get(idx).map_or(b"".as_slice(), KBytes::as_slice);
                return support::input_error(ctx, "fold", op, code);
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
                        fold_line(&mut self.out_buf, text.as_slice(), newline, self.width, self.breaks, self.bytes_mode)?;
                    }
                }
            }
            support::check_out_cap(ctx, "fold", self.out_buf.len())?;
            if !ctx.fiber.out_len_ok(self.out_buf.len()) { return Err(Fail::Output); }
            self.phase = Phase::Flush;
        }
        if matches!(support::flush_chunks(ctx, &self.out_buf, &mut self.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
        Ok(CmdPoll::Done(0))
    }
}
