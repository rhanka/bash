// `mv` (spec L9b section 5.27); the transfer machine lives in `cp`.
use super::cmd_cp::{start_generic, F_NO_CLOBBER, F_VERBOSE, Mode, ScanSpec, Shape};
use super::{CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "mv", kind: CommandKind::Standard, flags: &["-f", "-n", "-v"], start }];

pub(crate) const HELP: &str = "mv - move (rename) files\n\nUsage: mv [OPTION]... SOURCE... DEST\n\nOptions:\n  -f, --force       do not prompt before overwriting\n  -n, --no-clobber  do not overwrite an existing file\n  -v, --verbose     explain what is being done\n      --help        display this help and exit\n";

const MV_SPEC: ScanSpec = ScanSpec {
    shorts: &[(b'f', 0), (b'n', F_NO_CLOBBER), (b'v', F_VERBOSE)],
    longs: &[(b"--force", 0), (b"--no-clobber", F_NO_CLOBBER), (b"--verbose", F_VERBOSE)],
    has_c: false,
};

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    start_generic(ctx, args, "mv", HELP, &MV_SPEC, Mode::Mv, Shape::Dest)
}
