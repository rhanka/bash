// L6b-3 S2. The executable stub delegates to a command. The shell builtin
// has a separate POST dispatch even when the stub is filtered out.
use super::{support, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec, NestedStdin};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "help", kind: CommandKind::Standard, flags: &[], start,
}];

const USAGE: &str = "help - display available commands\n\nUsage: help [command]\n\nOptions:\n  -h, --help    Show this help message\n\nIf a command name is provided, shows help for that command.\nOtherwise, lists all available commands.\n";

fn start(ctx: &mut CmdCtx<'_>, mut argv: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.charge_work(argv.len() as u64 + 1)?;
    if argv.is_empty() || argv.iter().any(|a| matches!(a.as_slice(), b"-h" | b"--help")) {
        return support::help(ctx, USAGE);
    }
    // Use the VM's nested command path so even spaces and shell syntax
    // in the command name stay literal and the usual depth limit applies.
    argv.truncate(1);
    argv.try_push(super::bytes_in(b"--help", ctx.live_budget())?)?;
    ctx.fiber.nested_cmd_hit = true;
    Ok(CmdPoll::Request { argv, stdin: NestedStdin::Forward })
}
