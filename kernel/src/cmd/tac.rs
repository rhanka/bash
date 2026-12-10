use super::support::{self, lines::{index_lines, line_bytes}, Dash, Inputs};
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::TryClone;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "tac", kind: CommandKind::Standard, flags: &[], start }];

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let mut operands = KVec::new_in(ctx.live_budget());
    for arg in args.iter() { operands.try_push(arg.try_clone()?)?; }
    let b = ctx.live_budget().clone();
    let mut frame = TacFrame { inputs: Inputs::new(ctx, "tac", operands, Dash::Stdin)?, phase: 0, idx: 0, rev: 0, out_buf: KChunks::new_in(&b), written: 0, line: KVec::new_in(&b) };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

struct TacFrame { inputs: Inputs, phase: u8, idx: usize, rev: usize, out_buf: KChunks, written: u64, line: KVec<u8> }

impl CmdFrame for TacFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if self.phase == 0 {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            self.phase = 1;
        }
        if self.phase == 1 {
            while let Some(inp) = self.inputs.inputs().get(self.idx) {
                let lines = index_lines(&inp.data, &mut |u| ctx.charge_work(u))?;
                while self.rev < lines.len() {
                    if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                    let Some(ix) = lines.get(lines.len().saturating_sub(1).saturating_sub(self.rev)) else { break; };
                    line_bytes(&inp.data, ix, &mut self.line)?;
                    ctx.charge_work(1u64.saturating_add((ix.end.saturating_sub(ix.start)).div_ceil(256)))?;
                    self.out_buf.try_append(&self.line)?;
                    self.out_buf.try_append(b"\n")?;
                    self.rev = self.rev.saturating_add(1);
                }
                self.idx = self.idx.saturating_add(1);
                self.rev = 0;
            }
            let (out_cap, str_cap) = (ctx.limits().vals[I_OUTPUT_SIZE], ctx.limits().vals[I_STRING_LENGTH]);
            let (cap, cname) = if out_cap <= str_cap { (out_cap, "maxOutputSize") } else { (str_cap, "maxStringLength") };
            if self.out_buf.len() > cap { return Err(support::limit(ctx, "tac", "output size", cap, true, cname)); }
            if !ctx.fiber.out_len_ok(self.out_buf.len()) { return Err(Fail::Output); }
            self.phase = 2;
        }
        if matches!(support::flush_chunks(ctx, &self.out_buf, &mut self.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
        self.inputs.write_failures(ctx)?;
        Ok(CmdPoll::Done(i32::from(self.inputs.any_failed())))
    }
}
