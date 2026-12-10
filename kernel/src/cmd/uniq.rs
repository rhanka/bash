use super::support::lines::LineFrame;
use super::{CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec, Outcome};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "uniq", kind: CommandKind::Standard, flags: &["-c", "-d", "-u", "-i"], start }];

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let _ = (ctx, args);
    Ok(CmdPoll::Done(1))
}

#[inline(never)]
pub(crate) fn resume(f: &mut LineFrame, ctx: &mut CmdCtx<'_>, _outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
    let _ = (f, ctx);
    Ok(CmdPoll::Done(1))
}
