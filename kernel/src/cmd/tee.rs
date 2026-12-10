use super::cmd_cat::scan_mixed;
use super::support::{help, wants_help};
use super::{CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "tee",
    kind: CommandKind::Standard,
    flags: &["-a"],
    start,
}];

const HELP: &str = "tee - read from stdin and write to stdout and files\n\nUsage: tee [OPTION]... [FILE]...\n\nOptions:\n  -a, --append     append to the given FILEs, do not overwrite\n      --help       display this help and exit\n";

const TEE_LONGS: &[(&[u8], u8)] = &[(b"--append", b'a')];

fn tee_short_bit(c: u8) -> u8 {
    if c == b'a' { 1 } else { 255 }
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if wants_help(&args) {
        return help(ctx, HELP);
    }
    let (_mask, _operands) = match scan_mixed(ctx, "tee", args, TEE_LONGS, tee_short_bit)? {
        Ok(v) => v,
        Err(poll) => return Ok(poll),
    };
    Ok(CmdPoll::Done(0))
}
