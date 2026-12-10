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
                if !rest.is_empty() {
                    format = Some(bytes_in(rest, budget)?);
                } else if let Some(next) = args.get(i.saturating_add(1)) {
                    let value = bytes_in(next.as_slice(), budget)?;
                    format = if value.is_empty() { None } else { Some(value) };
                    consumed_next = true;
                } else {
                    return Ok(Err(support::usage_error(ctx, cmd, b"option requires an argument -- 'c'", 1)?));
                }
                break;
            }
            let mut bit = None;
            let mut j = 0usize;
            while let Some((ch, fb)) = spec.shorts.get(j) {
                if *ch == b {
                    bit = Some(*fb);
                    break;
                }
                j = j.saturating_add(1);
            }
            match bit {
                Some(fb) => flags |= fb,
                None => return Ok(Err(support::invalid_bundle_opt(ctx, cmd, w.get(p..).unwrap_or(b""))?)),
            }
            p = p.saturating_add(1);
        }
        i = i.saturating_add(1);
        if consumed_next {
            i = i.saturating_add(1);
        }
    }
    Ok(Ok(Scanned { flags, operands, format }))
}

/// Stdout twin of `support::write_stderr_parts`: charge and length-check the whole
/// part list, then write it.
#[inline(never)]
pub(crate) fn wout(ctx: &mut CmdCtx<'_>, parts: &[&[u8]]) -> Result<(), Fail> {
    let mut total = 0u64;
    for part in parts {
        total = match total.checked_add(part.len() as u64) {
            Some(t) => t,
            None => return Err(Fail::Output),
        };
    }
    ctx.charge_work(total.div_ceil(BYTE_CHUNK as u64).max(1))?;
    if !ctx.fiber.out_len_ok(total) {
        return Err(Fail::Output);
    }
    for part in parts {
        ctx.stdout(part)?;
    }
    Ok(())
}

pub(crate) const P_SRC_STAT: u8 = 1;
pub(crate) const P_ACT: u8 = 4;
pub(crate) const P_REMOVE_LINK: u8 = 5;
pub(crate) const P_TARGET_STAT: u8 = 6;
pub(crate) const P_CREATE: u8 = 7;
pub(crate) const P_READLINK: u8 = 8;
pub(crate) const P_STAT: u8 = 9;
pub(crate) const P_DONE: u8 = 10;

fn local_kind(ctx: &mut CmdCtx<'_>, path: &[u8]) -> Option<Kind> {
    let abs = ctx.vfs().resolve(ctx.cwd(), path).ok()?;
    match ctx.vfs().op(crate::fs::Op::Stat(&abs)) {
        Ok(crate::fs::Ok_::Info(info)) => Some(info.kind),
        _ => None,
    }
}

fn local_exists(ctx: &mut CmdCtx<'_>, path: &[u8]) -> bool {
    let abs = match ctx.vfs().resolve(ctx.cwd(), path) {
        Ok(p) => p,
        Err(_) => return false,
    };
    matches!(ctx.vfs().op(crate::fs::Op::Exists(&abs)), Ok(crate::fs::Ok_::Flag(true)))
}

/// The one resumable machine of the five S6 commands (spec section 4.3): one in-flight
/// `VfsAccess` at a time, diagnostics written as they are found.
pub(crate) struct Loop {
    pub(crate) mode: Mode,
    pub(crate) flags: u8,
    pub(crate) args: KVec<KBytes>,
    pub(crate) i: usize,
    pub(crate) phase: u8,
    pub(crate) access: Option<VfsAccess>,
    pub(crate) failed: bool,
    pub(crate) dest_is_dir: bool,
    pub(crate) src_kind: Kind,
    pub(crate) cur_dest: KBytes,
    pub(crate) dst_real: Option<KBytes>,
    pub(crate) format: Option<KBytes>,
    pub(crate) cur: KBytes,
    pub(crate) visited: KBytes,
    pub(crate) hops: u64,
}

pub(crate) fn start_loop(
    ctx: &mut CmdCtx<'_>,
    mode: Mode,
    flags: u8,
    operands: KVec<KBytes>,
    format: Option<KBytes>,
) -> Result<CmdPoll, Fail> {
    let budget = ctx.live_budget().clone();
    let mut dest_is_dir = false;
    if mode == Mode::Cp || mode == Mode::Mv {
        let dest = operands.last().map_or(b"".as_slice(), KBytes::as_slice);
        dest_is_dir = local_kind(ctx, dest) == Some(Kind::Dir);
        if operands.len() > 2 && !dest_is_dir {
            let cmd: &[u8] = if mode == Mode::Mv { b"mv" } else { b"cp" };
            support::write_stderr_parts(ctx, &[cmd, b": target '", dest, b"' is not a directory\n"])?;
            return Ok(CmdPoll::Done(1));
        }
    }
    let phase = match mode {
        Mode::Cp | Mode::Mv => P_SRC_STAT,
        Mode::Ln => {
            if flags & F_FORCE != 0 {
                P_REMOVE_LINK
            } else if flags & F_SYMBOLIC != 0 {
                P_CREATE
            } else {
                P_TARGET_STAT
            }
        }
        Mode::Readlink => P_READLINK,
        Mode::Stat => P_STAT,
    };
    let mut frame = Loop {
        mode,
        flags,
        args: operands,
        i: 0,
        phase,
        access: None,
        failed: false,
        dest_is_dir,
        src_kind: Kind::File,
        cur_dest: KBytes::new_in(&budget),
        dst_real: None,
        format,
