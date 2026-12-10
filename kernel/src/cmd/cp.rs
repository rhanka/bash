// `cp` and the shared resumable machine of `mv`, `ln`, `readlink` and `stat` (spec L9b sections 5.26-5.30).
use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::BYTE_CHUNK;
use crate::fs::{Code, Kind};
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "cp", kind: CommandKind::Standard, flags: &["-r", "-R", "-n", "-p", "-v"], start }];

const HELP: &str = "cp - copy files and directories\n\nUsage: cp [OPTION]... SOURCE... DEST\n\nOptions:\n  -r, -R, --recursive  copy directories recursively\n  -n, --no-clobber     do not overwrite an existing file\n  -p, --preserve       preserve file attributes\n  -v, --verbose        explain what is being done\n      --help           display this help and exit\n";

pub(crate) const F_RECURSIVE: u8 = 1;
pub(crate) const F_NO_CLOBBER: u8 = 2;
pub(crate) const F_VERBOSE: u8 = 4;
pub(crate) const F_SYMBOLIC: u8 = 8;
pub(crate) const F_FORCE: u8 = 16;
pub(crate) const F_CANON: u8 = 32;

const CP_SPEC: ScanSpec = ScanSpec {
    shorts: &[(b'r', F_RECURSIVE), (b'R', F_RECURSIVE), (b'n', F_NO_CLOBBER), (b'p', 0), (b'v', F_VERBOSE)],
    longs: &[(b"--recursive", F_RECURSIVE), (b"--no-clobber", F_NO_CLOBBER), (b"--preserve", 0), (b"--verbose", F_VERBOSE)],
    has_c: false,
};

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    start_generic(ctx, args, "cp", HELP, &CP_SPEC, Mode::Cp, Shape::Dest)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Cp,
    Mv,
    Ln,
    Readlink,
    Stat,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    Dest,
    Ln,
    Plain,
}

pub(crate) struct ScanSpec {
    pub(crate) shorts: &'static [(u8, u8)],
    pub(crate) longs: &'static [(&'static [u8], u8)],
    pub(crate) has_c: bool,
}

pub(crate) struct Scanned {
    pub(crate) flags: u8,
    pub(crate) operands: KVec<KBytes>,
    pub(crate) format: Option<KBytes>,
}

pub(crate) fn start_generic(
    ctx: &mut CmdCtx<'_>,
    args: KVec<KBytes>,
    cmd: &'static str,
    help: &'static str,
    spec: &ScanSpec,
    mode: Mode,
    shape: Shape,
) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) {
        return support::help(ctx, help);
    }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let scanned = match scan(ctx, cmd, &args, spec)? {
        Ok(s) => s,
        Err(poll) => return Ok(poll),
    };
    match shape {
        Shape::Dest if scanned.operands.len() < 2 => {
            return support::usage_error(ctx, cmd, b"missing destination file operand", 1);
        }
        Shape::Plain if scanned.operands.is_empty() => {
            return support::usage_error(ctx, cmd, b"missing operand", 1);
        }
        Shape::Ln => {
            if scanned.operands.len() < 2 {
                return support::usage_error(ctx, cmd, b"missing file operand", 1);
            }
            if scanned.operands.len() > 2 {
                let third = scanned.operands.get(2).map_or(b"".as_slice(), KBytes::as_slice);
                ctx.charge_work(1)?;
                support::write_stderr_parts(ctx, &[cmd.as_bytes(), b": extra operand '", third, b"'\n"])?;
                return Ok(CmdPoll::Done(1));
            }
        }
        _ => {}
    }
    start_loop(ctx, mode, scanned.flags, scanned.operands, scanned.format)
}

/// Shared option scan of the five S6 commands: options and operands mixed, first `--`
/// ends options, bundles letter by letter, `-c` consumes the rest of its word or the next.
/// An empty `-c` value means no format. Operands are copied owned.
pub(crate) fn scan(
    ctx: &mut CmdCtx<'_>,
    cmd: &str,
    args: &[KBytes],
    spec: &ScanSpec,
) -> Result<Result<Scanned, CmdPoll>, Fail> {
    let budget = ctx.live_budget();
    let mut flags = 0u8;
    let mut operands = KVec::new_in(budget);
    let mut format: Option<KBytes> = None;
    let mut options_done = false;
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if options_done || w == b"-" || !w.starts_with(b"-") {
            operands.try_push(bytes_in(w, budget)?)?;
            i = i.saturating_add(1);
            continue;
        }
        if w == b"--" {
            options_done = true;
            i = i.saturating_add(1);
            continue;
        }
        if w.starts_with(b"--") {
            let mut bit = None;
            let mut j = 0usize;
            while let Some((name, b)) = spec.longs.get(j) {
                if *name == w {
                    bit = Some(*b);
                    break;
                }
                j = j.saturating_add(1);
            }
            match bit {
                Some(b) => flags |= b,
                None => return Ok(Err(support::unknown_option(ctx, cmd, w)?)),
            }
            i = i.saturating_add(1);
            continue;
        }
        let mut p = 1usize;
        let mut consumed_next = false;
        while let Some(&b) = w.get(p) {
            if spec.has_c && b == b'c' {
                let rest = w.get(p.saturating_add(1)..).unwrap_or(b"");
