use super::support::{self, lines::{index_into, ix_at, ix_count, line_bytes, line_frame, LineFrame, LineIx, K_PASTE}, Dash, Inputs};
use super::{dyn_frame, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
use crate::mem::TryClone;
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "paste", kind: CommandKind::Standard, flags: &["-d", "-s"], start }];

const HELP: &str = "paste - merge lines of files\n\nUsage: paste [OPTION]... [FILE]...\n\nDescription:\n  Write lines consisting of the sequentially corresponding lines from\n  each FILE, separated by TABs, to standard output.\n\n  With no FILE, or when FILE is -, read standard input.\n\nOptions:\n  -d, --delimiters=LIST   reuse characters from LIST instead of TABs\n  -s, --serial            paste one file at a time instead of in parallel\n      --help              display this help and exit\n\nExamples:\n  paste file1 file2       Merge file1 and file2 side by side\n  paste -d, file1 file2   Use comma as delimiter\n  paste -s file1          Paste all lines of file1 on one line\n  paste - - < file        Paste pairs of lines from file\n";

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    Ok(CmdPoll::Done(1))
}

#[inline(never)]
pub(crate) fn resume(_f: &mut LineFrame, _ctx: &mut CmdCtx<'_>, _outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
    Ok(CmdPoll::Done(0))
}
