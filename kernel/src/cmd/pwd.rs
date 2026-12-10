use super::{CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};
use crate::fiber::BYTE_CHUNK;
use crate::fs::{Ok_, Op};
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "pwd",
    kind: CommandKind::Standard,
    flags: &[],
    start,
}];

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    // The reference ignores operands and unknown options; the last of `-L`/`-P` wins.
    let mut physical = false;
    for arg in args.iter() {
        let arg = arg.as_slice();
        if arg == b"--" {
            break;
        }
        if arg.len() > 1 && arg[0] == b'-' {
            for &c in &arg[1..] {
                if c == b'P' {
                    physical = true;
                } else if c == b'L' {
                    physical = false;
                }
            }
        }
    }
    let cwd_owned: KBytes = if physical {
        match ctx.vfs().op(Op::RealPath(ctx.cwd())) {
            Ok(Ok_::Path(p)) => bytes_in(&p, ctx.live_budget())?,
            _ => bytes_in(ctx.cwd(), ctx.live_budget())?,
        }
    } else {
        bytes_in(ctx.cwd(), ctx.live_budget())?
    };
    let len = cwd_owned.len() + 1;
    if !ctx.fiber.out_len_ok(len as u64) {
        return Err(Fail::Output);
    }
    ctx.fiber.charge_work(len.div_ceil(BYTE_CHUNK) as u64)?;
    let mut line = KBytes::new_in(ctx.live_budget());
    line.try_reserve_exact(len)?;
    line.try_extend_from_slice(&cwd_owned)?;
    line.try_push(b'\n')?;
    ctx.stdout(&line)?;
    Ok(CmdPoll::Done(0))
}
