// `readlink` (spec L9b section 5.29) on the shared machine in `cp`.
use super::cmd_cp::{buf_to, Loop, F_CANON, P_ACT, P_DONE};
use super::support::{cp_frame, fs_err};
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, VfsReply};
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
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

impl Loop {
    /// Canonicalization setup (section 5.29 step 1-2): the operand made absolute and
    /// normalized (never `real_path`), recorded as the first visited path. The hop
    /// count rides `count.value`, the visited set `dst_real` (BR-s6c-EX1).
    pub(crate) fn begin_canon(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        self.count.value = 0;
        let resolved = match ctx.vfs().resolve(ctx.cwd(), self.src()) {
            Ok(p) => p,
            Err(c) => return Err(fs_err::fail_of(c)),
        };
        let mut visited = KBytes::new_in(ctx.live_budget());
        visited.try_extend_from_slice(&resolved)?;
        visited.try_push(b'\n')?;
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
                self.count.value = self.count.value.saturating_add(1);
                let max_loop = match crate::limits::index_of("maxLoopIterations") {
                    Some(index) => ctx.limits().vals[index],
                    None => 0,
                };
                if self.count.value > max_loop {
                    return Err(support::limit(ctx, "readlink", "iteration", max_loop, false, "maxLoopIterations"));
                }
                let q = {
                    let cur = self.cur_dest.as_slice();
                    let dir: &[u8] = match cur.iter().rposition(|&b| b == b'/') {
                        Some(0) | None => b"/",
                        Some(pos) => cur.get(..pos).unwrap_or(b"/"),
                    };
                    match ctx.vfs().resolve(dir, target.as_slice()) {
                        Ok(p) => p,
                        Err(c) => return Err(fs_err::fail_of(c)),
                    }
                };
                let seen = self.dst_real.as_ref().map_or(false, |visited| visited.split(|&c| c == b'\n').any(|seg| seg == q.as_slice()));
                if seen {
                    buf_to(&mut self.out, ctx, &[&q, b"\n"])?;
                    return self.advance_rl(ctx);
                }
                if let Some(visited) = self.dst_real.as_mut() {
                    visited.try_extend_from_slice(&q)?;
                    visited.try_push(b'\n')?;
                }
                self.cur_dest = bytes_in(&q, ctx.live_budget())?;
                Ok(())
            }
            _ => {
                buf_to(&mut self.out, ctx, &[self.cur_dest.as_slice(), b"\n"])?;
                self.advance_rl(ctx)
            }
        }
    }
}
