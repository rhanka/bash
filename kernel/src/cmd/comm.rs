use super::support::{
    self,
    slice::{leaf_frame, LeafKind, LeafPhase as Phase, SliceFrame as LeafFrame},
    lines::{LineOut, LineStep},
    Dash, Inputs,
};
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome};
use crate::mem::TryClone;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "comm", kind: CommandKind::Standard, flags: &["-1", "-2", "-3"], start }];

const HELP: &str = "comm - compare two sorted files line by line\n\nUsage: comm [OPTION]... FILE1 FILE2\n\nOptions:\n  -1             suppress column 1 (lines unique to FILE1)\n  -2             suppress column 2 (lines unique to FILE2)\n  -3             suppress column 3 (lines that appear in both files)\n      --help     display this help and exit\n";

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let mut suppress = [false; 3];
    let mut operands = KVec::new_in(ctx.live_budget());
    for arg in args.iter() {
        let w = arg.as_slice();
        if w.starts_with(b"--") {
            return support::unknown_option(ctx, "comm", w);
        } else if w.len() > 1 && w.starts_with(b"-") && w.get(1..).is_some_and(|d| !d.is_empty() && d.iter().all(|b| matches!(b, b'1' | b'2' | b'3'))) {
            for &d in w.get(1..).unwrap_or(b"") { suppress[(d - b'1') as usize] = true; }
        } else if w.len() > 1 && w.starts_with(b"-") {
            return support::unknown_option(ctx, "comm", w);
        } else {
            operands.try_push(arg.try_clone()?)?;
        }
    }
    if operands.len() != 2 {
        return support::write_stderr_parts(ctx, &[b"comm: missing operand\nTry 'comm --help' for more information.\n"]).map(|()| CmdPoll::Done(1));
    }
    let mut inputs = Inputs::new(ctx, "comm", operands, Dash::Stdin)?;
    inputs.set_repeat_stdin();
    let b = ctx.live_budget().clone();
    let mut frame = leaf_frame(LeafKind::Comm, inputs, &b);
    frame.suppress = suppress;
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

impl LeafFrame {
    #[inline(never)]
    pub(crate) fn resume_comm(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if matches!(self.sphase, Phase::Acquire) {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            if let Some((idx, _)) = self.inputs.first_failed() {
                let op = self.inputs.operands().get(idx).map_or(b"".as_slice(), KBytes::as_slice);
                support::write_stderr_parts(ctx, &[b"comm: ", op, b": No such file or directory\n"])?;
                return Ok(CmdPoll::Done(1));
            }
            self.sphase = Phase::Collect;
        }
        if matches!(self.sphase, Phase::Collect) {
            loop {
                match self.leaf_lines.poll_line(ctx, &self.inputs)? {
                    LineStep::Yield => return Ok(CmdPoll::Yield),
                    LineStep::Done => break,
                    LineStep::Line(out) => {
                        let LineOut { operand, text, .. } = out;
                        match operand {
                            Some(0) => self.left.try_push(text)?,
                            _ => self.right.try_push(text)?,
                        }
                    }
                }
            }
            self.sphase = Phase::Merge;
        }
        if matches!(self.sphase, Phase::Merge) {
            while self.mi < self.left.len() || self.mj < self.right.len() {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                let (i, j) = (self.mi, self.mj);
                let a = self.left.get(i);
                let b = self.right.get(j);
                let (col, line): (usize, &[u8]) = match (a, b) {
                    (Some(x), Some(y)) if x.as_slice() == y.as_slice() => { self.mi = i.saturating_add(1); self.mj = j.saturating_add(1); (2, x.as_slice()) }
                    (Some(x), Some(y)) if x.as_slice() < y.as_slice() => { self.mi = i.saturating_add(1); (0, x.as_slice()) }
                    (Some(x), None) => { self.mi = i.saturating_add(1); (0, x.as_slice()) }
                    (_, Some(y)) => { self.mj = j.saturating_add(1); (1, y.as_slice()) }
                    _ => break,
                };
                if self.suppress[col] { continue; }
                for t in 0..col {
                    if !self.suppress[t] { self.out_buf.try_append(b"\t")?; }
                }
                self.out_buf.try_append(line)?;
                self.out_buf.try_append(b"\n")?;
            }
            support::check_out_cap(ctx, "comm", self.out_buf.len())?;
            if !ctx.fiber.out_len_ok(self.out_buf.len()) { return Err(Fail::Output); }
            self.sphase = Phase::Flush;
        }
        if matches!(support::flush_chunks(ctx, &self.out_buf, &mut self.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
        Ok(CmdPoll::Done(0))
    }
}
