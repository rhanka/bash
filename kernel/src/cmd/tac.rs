use super::support::{self, lines::{ix_at, ix_count, line_bytes, LineFrame, K_TAC}, Dash, Inputs};
use super::{dyn_frame, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::TryClone;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "tac", kind: CommandKind::Standard, flags: &[], start }];

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let mut operands = KVec::new_in(ctx.live_budget());
    for arg in args.iter() { operands.try_push(arg.try_clone()?)?; }
    let inputs = Inputs::new(ctx, "tac", operands, Dash::Stdin)?;
    let mut frame = LineFrame::new(K_TAC, inputs, ctx.live_budget());
    let poll = <LineFrame as super::CmdFrame>::resume(&mut frame, ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = match KBox::try_new_in(frame, ctx.live_budget()) { Ok(b) => b, Err((mut back, e)) => { back.drop_fields(); return Err(Fail::Mem(e)); } };
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

#[inline(never)]
pub(crate) fn resume(f: &mut LineFrame, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
    if f.phase == 0 {
        if let Some(poll) = f.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
        f.phase = 1;
    }
    if f.phase == 1 {
        while f.ensure_lines(ctx, f.idx)? {
            while f.rev < ix_count(&f.lines) {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                let Some(ix) = ix_at(&f.lines, ix_count(&f.lines).saturating_sub(1).saturating_sub(f.rev)) else { break; };
                let Some(inp) = f.inputs.inputs().get(f.idx) else { break; };
                line_bytes(&inp.data, &ix, &mut f.line)?;
                ctx.charge_work(1u64.saturating_add((ix.end.saturating_sub(ix.start)).div_ceil(256)))?;
                f.out_buf.try_append(&f.line)?;
                f.out_buf.try_append(b"\n")?;
                f.rev = f.rev.saturating_add(1);
            }
            f.idx = f.idx.saturating_add(1);
            f.rev = 0;
        }
        let (out_cap, str_cap) = (ctx.limits().vals[I_OUTPUT_SIZE], ctx.limits().vals[I_STRING_LENGTH]);
        let (cap, cname) = if out_cap <= str_cap { (out_cap, "maxOutputSize") } else { (str_cap, "maxStringLength") };
        if f.out_buf.len() > cap { return Err(support::limit(ctx, "tac", "output size", cap, true, cname)); }
        if !ctx.fiber.out_len_ok(f.out_buf.len()) { return Err(Fail::Output); }
        f.phase = 2;
    }
    if matches!(support::flush_chunks(ctx, &f.out_buf, &mut f.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
    f.inputs.write_failures(ctx)?;
    Ok(CmdPoll::Done(i32::from(f.inputs.any_failed())))
}
