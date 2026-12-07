use super::{support, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "head",
    kind: CommandKind::Standard,
    flags: &["-n", "-c", "-q", "-v"],
    start,
}];

const HELP: &str = "head - output the first part of files\n\nUsage: head [OPTION]... [FILE]...\n\nOptions:\n  -c, --bytes=NUM    print the first NUM bytes\n  -n, --lines=NUM    print the first NUM lines (default 10)\n  -q, --quiet        never print headers giving file names\n  -v, --verbose      always print headers giving file names\n      --help         display this help and exit\n";

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    support::run_slice(ctx, args, "head", true, HELP)
}
