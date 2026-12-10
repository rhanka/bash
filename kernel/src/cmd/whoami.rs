use super::{CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "whoami", kind: CommandKind::Standard, flags: &[], start }];

fn start(ctx: &mut CmdCtx<'_>, _args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    const OUT: &[u8] = b"user\n";
    if !ctx.fiber.out_len_ok(OUT.len() as u64) { return Err(Fail::Output); }
    ctx.charge_work(1)?;
    ctx.stdout(OUT)?;
    Ok(CmdPoll::Done(0))
}
