use super::{support, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "clear", kind: CommandKind::Standard, flags: &[], start }];

const HELP: &str = "clear - clear the terminal screen\n\nUsage: clear [OPTIONS]\n\nOptions:\n      --help display this help and exit\n";

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    const OUT: &[u8] = b"\x1b[2J\x1b[H";
    if !ctx.fiber.out_len_ok(OUT.len() as u64) { return Err(Fail::Output); }
    ctx.charge_work(1)?;
    ctx.stdout(OUT)?;
    Ok(CmdPoll::Done(0))
}
