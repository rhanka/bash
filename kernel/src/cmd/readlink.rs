// `readlink` (spec L9b section 5.29) on the shared machine in `cp`.
use super::cmd_cp::{buf_to, Loop, F_CANON, P_ACT, P_DONE};
use super::support::{cp_frame, fs_err};
use super::{support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec, VfsReply};
use crate::fs::Code;
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "readlink", kind: CommandKind::Standard, flags: &["-f", "-e"], start }];

const HELP: &str = "readlink - print resolved symbolic links or canonical file names\n\nUsage: readlink [OPTIONS] FILE...\n\nOptions:\n  -f      canonicalize by following every symlink in every component of the given name recursively\n      --help display this help and exit\n";

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) {
        return support::help(ctx, HELP);
    }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget();
    let mut flags = 0u8;
    let mut operands = KVec::new_in(budget);
    let mut options_done = false;
    for arg in &args {
        let w = arg.as_slice();
        if options_done || w == b"-" || !w.starts_with(b"-") {
            operands.try_push(bytes_in(w, budget)?)?;
            continue;
        }
        if w == b"--" {
            options_done = true;
            continue;
        }
        if w.starts_with(b"--") {
            if w == b"--canonicalize" {
                flags |= F_CANON;
                continue;
            }
            return support::unknown_option(ctx, "readlink", w);
        }
        let mut p = 1usize;
        while let Some(&b) = w.get(p) {
            if b == b'f' {
                flags |= F_CANON;
            } else {
                return support::invalid_bundle_opt(ctx, "readlink", w.get(p..).unwrap_or(b""));
            }
            p = p.saturating_add(1);
        }
    }
    if operands.is_empty() {
        return support::usage_error(ctx, "readlink", b"missing operand", 1);
    }
    let mut frame = cp_frame(ctx, "readlink", flags, operands, false, P_ACT, None)?;
    if flags & F_CANON != 0 {
        frame.begin_canon(ctx)?;
    }
    let poll = frame.resume(ctx, None)?;
    frame.finish(ctx, poll)
}

/// The logical spelling of the path `resolve` makes absolute and normalized
/// (spec 5.29 step 1): a live `/dev/fd` key comes back from `resolve` in the
/// kernel-private `/dev/fd\0<ns>` form, so that prefix is folded back to
/// `/dev/fd` here. The result is safe to print and to record as visited, and
/// each `VfsAccess::read_link` call re-resolves it internally per hop. The
/// private form is the only NUL-bearing key a script path can resolve to.
#[inline(never)]
fn logical_path(ctx: &CmdCtx<'_>, base: &[u8], path: &[u8]) -> Result<KBytes, Fail> {
    let resolved = match ctx.vfs().resolve(base, path) {
        Ok(p) => p,
        Err(c) => return Err(fs_err::fail_of(c)),
    };
    let mut out = KBytes::new_in(ctx.live_budget());
    if resolved.starts_with(b"/dev/fd\0") {
        let mut i = 8usize;
        while matches!(resolved.get(i), Some(b) if b.is_ascii_digit()) {
            i = i.saturating_add(1);
        }
        out.try_extend_from_slice(b"/dev/fd")?;
        out.try_extend_from_slice(resolved.get(i..).unwrap_or(b""))?;
    } else {
        out.try_extend_from_slice(&resolved)?;
    }
    Ok(out)
}

/// Visited-set entries are length-prefixed (`u32` little-endian, then the exact
/// path bytes) in the same budgeted slot, so a path holding `\n` (or any other
/// byte) can neither forge nor hide an entry.
fn visited_push(visited: &mut KBytes, path: &[u8]) -> Result<(), Fail> {
    let len = u32::try_from(path.len()).unwrap_or(u32::MAX);
    visited.try_extend_from_slice(&len.to_le_bytes())?;
    visited.try_extend_from_slice(path)?;
    Ok(())
}

fn visited_has(visited: &[u8], path: &[u8]) -> bool {
    let mut off = 0usize;
    while off < visited.len() {
        let Some(hdr) = visited.get(off..off.saturating_add(4)) else { break; };
        let len = hdr.iter().rev().fold(0usize, |n, &b| n.saturating_mul(256).saturating_add(usize::from(b)));
        let start = off.saturating_add(4);
        let Some(seg) = visited.get(start..start.saturating_add(len)) else { break; };
        if seg == path {
            return true;
        }
        off = start.saturating_add(len);
    }
    false
}

impl Loop {
    /// Canonicalization setup (section 5.29 step 1-2): the operand made absolute and
    /// normalized (never `real_path`), recorded as the first visited path. The hop
    /// count rides `count.value`, the visited set `dst_real` (BR-s6c-EX1).
    pub(crate) fn begin_canon(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        self.slice_count.value = 0;
        let resolved = logical_path(ctx, ctx.cwd(), self.src())?;
        let mut visited = KBytes::new_in(ctx.live_budget());
        visited_push(&mut visited, &resolved)?;
        self.dst_real = Some(visited);
        self.cur_dest = resolved;
        Ok(())
    }
    fn advance_rl(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        self.inputs.advance();
        if self.inputs.index() >= self.inputs.operands().len() {
            self.cphase = P_DONE;
        } else if self.flags & F_CANON != 0 {
            self.begin_canon(ctx)?;
        }
        Ok(())
    }
    #[inline(never)]
    pub(crate) fn reply_readlink(&mut self, ctx: &mut CmdCtx<'_>, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        if self.flags & F_CANON == 0 {
            return match reply {
                Ok(VfsReply::Path(p)) => {
                    buf_to(&mut self.out, ctx, &[&p, b"\n"])?;
                    self.advance_rl(ctx)
                }
                _ => {
                    self.failed = true;
                    self.advance_rl(ctx)
                }
            };
        }
        match reply {
            Ok(VfsReply::Path(target)) => {
                self.slice_count.value = self.slice_count.value.saturating_add(1);
                let max_loop = match crate::limits::index_of("maxLoopIterations") {
                    Some(index) => ctx.limits().vals[index],
                    None => 0,
                };
                if self.slice_count.value > max_loop {
                    return Err(support::limit(ctx, "readlink", "iteration", max_loop, false, "maxLoopIterations"));
                }
                let q = {
                    let cur = self.cur_dest.as_slice();
                    let dir: &[u8] = match cur.iter().rposition(|&b| b == b'/') {
                        Some(0) | None => b"/",
                        Some(pos) => cur.get(..pos).unwrap_or(b"/"),
                    };
                    logical_path(ctx, dir, target.as_slice())?
                };
                let seen = self.dst_real.as_ref().is_some_and(|visited| visited_has(visited, &q));
                if seen {
                    buf_to(&mut self.out, ctx, &[&q, b"\n"])?;
                    return self.advance_rl(ctx);
                }
                if let Some(visited) = self.dst_real.as_mut() {
                    visited_push(visited, &q)?;
                }
                self.cur_dest = q;
                Ok(())
            }
            _ => {
                buf_to(&mut self.out, ctx, &[self.cur_dest.as_slice(), b"\n"])?;
                self.advance_rl(ctx)
            }
        }
    }
}
