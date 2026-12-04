use super::{CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};
use crate::fiber::BYTE_CHUNK;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "pwd",
    kind: CommandKind::Standard,
    flags: &[],
    start,
}];

fn start(ctx: &mut CmdCtx<'_>, _args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let cwd = ctx.cwd();
    let len = cwd.len() + 1;
    if !ctx.fiber.out_len_ok(len as u64) {
        return Err(Fail::Output);
    }
    ctx.fiber.charge_work(len.div_ceil(BYTE_CHUNK) as u64)?;
    let mut line = KBytes::new_in(ctx.live_budget());
    line.try_reserve_exact(len)?;
    line.try_extend_from_slice(cwd)?;
    line.try_push(b'\n')?;
    ctx.stdout(&line)?;
    Ok(CmdPoll::Done(0))
}
