// `readlink` (spec L9b section 5.29) on the shared machine in `cp`.
use super::cmd_cp::{buf_to, start_generic, Loop, Mode, ScanSpec, Shape, F_CANON, P_DONE};
use super::support::fs_err;
use super::{CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec, VfsReply};
use crate::fs::Code;
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "readlink", kind: CommandKind::Standard, flags: &["-f", "-e"], start }];

const HELP: &str = "readlink - print resolved symbolic links or canonical file names\n\nUsage: readlink [OPTIONS] FILE...\n\nOptions:\n  -f      canonicalize by following every symlink in every component of the given name recursively\n      --help display this help and exit\n";

const RL_SPEC: ScanSpec = ScanSpec {
    shorts: &[(b'f', F_CANON)],
    longs: &[(b"--canonicalize", F_CANON)],
    has_c: false,
};

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    start_generic(ctx, args, "readlink", HELP, &RL_SPEC, Mode::Readlink, Shape::Plain)
}

impl Loop {
    pub(crate) fn begin_canon(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        self.hops = 0;
        self.visited.clear();
        let resolved = ctx.vfs().resolve(ctx.cwd(), self.src());
        self.cur = match resolved {
            Ok(p) => p,
            Err(c) => return Err(fs_err::fail_of(c)),
        };
        self.visited.try_extend_from_slice(&self.cur)?;
        self.visited.try_push(b'\n')?;
        Ok(())
    }
    fn advance(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        self.i = self.i.saturating_add(1);
        if self.i >= self.args.len() {
            self.phase = P_DONE;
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
                    self.advance(ctx)
                }
                _ => {
                    self.failed = true;
                    self.advance(ctx)
                }
            };
        }
        match reply {
            Ok(VfsReply::Path(target)) => {
                self.hops = self.hops.saturating_add(1);
                let max_loop = match crate::limits::index_of("maxLoopIterations") {
                    Some(index) => ctx.limits().vals[index],
                    None => 0,
                };
                if self.hops > max_loop {
                    return Err(super::support::limit(ctx, "readlink", "iteration", max_loop, false, "maxLoopIterations"));
                }
                let q = {
                    let cur = self.cur.as_slice();
                    let dir: &[u8] = match cur.iter().rposition(|&b| b == b'/') {
                        Some(0) | None => b"/",
                        Some(pos) => cur.get(..pos).unwrap_or(b"/"),
                    };
                    match ctx.vfs().resolve(dir, target.as_slice()) {
                        Ok(p) => p,
                        Err(c) => return Err(fs_err::fail_of(c)),
                    }
                };
                if self.visited.split(|&c| c == b'\n').any(|seg| seg == q.as_slice()) {
                    buf_to(&mut self.out, ctx, &[&q, b"\n"])?;
                    return self.advance(ctx);
                }
                self.visited.try_extend_from_slice(&q)?;
                self.visited.try_push(b'\n')?;
                self.cur = bytes_in(&q, ctx.live_budget())?;
                Ok(())
            }
            _ => {
                buf_to(&mut self.out, ctx, &[self.cur.as_slice(), b"\n"])?;
                self.advance(ctx)
            }
        }
    }
}
