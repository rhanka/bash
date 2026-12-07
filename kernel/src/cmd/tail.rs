use super::{support, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "tail",
    kind: CommandKind::Standard,
    flags: &["-n", "-c", "-q", "-v"],
    start,
}];

const HELP: &str = "tail - output the last part of files\n\nUsage: tail [OPTION]... [FILE]...\n\nOptions:\n  -c, --bytes=NUM    print the last NUM bytes\n  -n, --lines=NUM    print the last NUM lines (default 10)\n  -n +NUM            print starting from line NUM\n  -q, --quiet        never print headers giving file names\n  -v, --verbose      always print headers giving file names\n      --help         display this help and exit\n";

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    support::run_slice(ctx, args, "tail", false, HELP)
}
