use super::{support, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};
use crate::fiber::BYTE_CHUNK;
use crate::mem::KChunks;
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[
    CommandSpec { name: "bash", kind: CommandKind::Standard, flags: &["-c"], start: start_bash },
    CommandSpec { name: "sh", kind: CommandKind::Standard, flags: &["-c"], start: start_sh },
];

macro_rules! help_text {
    ($head:literal) => {
        concat!(
            $head,
            "\nUsage: bash [OPTIONS] [SCRIPT_FILE] [ARGUMENTS...]\n\n",
            "Options:\n",
            "  -c COMMAND  execute COMMAND string\n",
            "      --help  display this help and exit\n\n",
            "Notes:\n",
            "  Without -c, reads and executes commands from SCRIPT_FILE.\n",
            "  Arguments are passed as $1, $2, etc. to the script.\n",
            "  $0 is set to the script name (or \"bash\" with -c).\n",
        )
    };
}

const HELP_BASH: &str = help_text!("bash - execute shell commands or scripts\n");
const HELP_SH: &str = help_text!("sh - execute shell commands or scripts (POSIX shell)\n");

fn start_bash(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    start_shell(ctx, args, false)
}

fn start_sh(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    start_shell(ctx, args, true)
}

fn copy_chunks_source(ctx: &mut CmdCtx<'_>, chunks: &KChunks) -> Result<KBytes, Fail> {
    let (cap, cap_fail) = ctx.fiber.source_read_cap();
    let len = chunks.len();
    if len > cap {
        return Err(cap_fail);
    }
    let cap_usize = usize::try_from(len).map_err(|_| cap_fail)?;
    let mut source = KBytes::with_capacity_in(cap_usize, ctx.live_budget())?;
    for chunk in chunks.chunks() {
        ctx.charge_work(1 + (chunk.len() as u64) / (BYTE_CHUNK as u64))?;
        source.try_extend_from_slice(chunk)?;
    }
    Ok(source)
}

fn start_shell(ctx: &mut CmdCtx<'_>, mut args: KVec<KBytes>, sh: bool) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) {
        return support::help(ctx, if sh { HELP_SH } else { HELP_BASH });
    }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let invoked = if sh { b"sh".as_slice() } else { b"bash".as_slice() };
    let budget = ctx.live_budget().clone();
    if args.len() >= 2 && args[0].as_slice() == b"-c" {
        let source = core::mem::replace(&mut args[1], KBytes::new_in(&budget));
        if args.get(2).is_none_or(|a| a.is_empty()) {
            let name = bytes_in(invoked, &budget)?;
            if args.len() >= 3 {
                args[2] = name;
            } else {
                args[1] = name;
                args.truncate(2);
                args.remove(0);
                return Ok(ctx.script_poll(Some(source), sh, args));
            }
        }
        args.remove(0);
        args.remove(0);
        return Ok(ctx.script_poll(Some(source), sh, args));
    }
    if args.is_empty() {
        let chunks = core::mem::replace(ctx.stdin(), KChunks::new_in(&budget));
        let res = copy_chunks_source(ctx, &chunks);
        *ctx.stdin() = chunks;
        let source = res?;
        args.try_push(bytes_in(invoked, &budget)?)?;
        return Ok(ctx.script_poll(Some(source), sh, args));
    }
    Ok(ctx.script_poll(None, sh, args))
}
