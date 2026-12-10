// `ln` (spec L9b section 5.28) on the shared machine in `cp`.
use super::cmd_cp::{buf_to, start_generic, Loop, Mode, ScanSpec, Shape, F_FORCE, F_SYMBOLIC, F_VERBOSE, P_CREATE, P_DONE, P_LINK_STAT, P_REMOVE_LINK, P_TARGET_STAT};
use super::support::fs_err;
use super::{CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec, VfsReply};
use crate::fs::Code;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "ln", kind: CommandKind::Standard, flags: &["-s", "-f", "-n", "-v"], start }];

const HELP: &str = "ln - make links between files\n\nUsage: ln [OPTIONS] TARGET LINK_NAME\n\nOptions:\n  -s      create a symbolic link instead of a hard link\n  -f      remove existing destination files\n  -n      treat LINK_NAME as a normal file if it is a symbolic link to a directory\n  -v      print name of each linked file\n      --help display this help and exit\n";

const LN_SPEC: ScanSpec = ScanSpec {
    shorts: &[(b's', F_SYMBOLIC), (b'f', F_FORCE), (b'n', 0), (b'v', F_VERBOSE)],
    longs: &[(b"--symbolic", F_SYMBOLIC), (b"--force", F_FORCE), (b"--no-dereference", 0), (b"--verbose", F_VERBOSE)],
    has_c: false,
};

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    start_generic(ctx, args, "ln", HELP, &LN_SPEC, Mode::Ln, Shape::Ln)
}

impl Loop {
    #[inline(never)]
    fn create_failed(&mut self, ctx: &mut CmdCtx<'_>, code: Code) -> Result<(), Fail> {
        let phrase: &[u8] = if self.flags & F_SYMBOLIC != 0 {
            b"failed to create symbolic link"
        } else {
            b"failed to create link"
        };
        let link = self.inputs.operands().get(1).map_or(b"".as_slice(), KBytes::as_slice);
        buf_to(&mut self.err, ctx, &[b"ln: ", phrase, b" '", link, b"': ", fs_err::reason(code).as_bytes(), b"\n"])?;
        self.failed = true;
        self.cphase = P_DONE;
        Ok(())
    }
    fn after_remove(&mut self) {
        self.cphase = if self.flags & F_SYMBOLIC != 0 { P_CREATE } else { P_TARGET_STAT };
    }
    #[inline(never)]
    pub(crate) fn reply_ln(&mut self, ctx: &mut CmdCtx<'_>, phase: u8, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        match phase {
            P_REMOVE_LINK => match reply {
                Ok(_) => {
                    self.after_remove();
                    Ok(())
                }
                Err(Code::NotFound) => {
                    self.after_remove();
                    Ok(())
                }
                Err(code) => self.create_failed(ctx, code),
            },
            P_LINK_STAT => match reply {
                Ok(_) => self.create_failed(ctx, Code::Exists),
                Err(_) => {
                    self.cphase = P_TARGET_STAT;
                    Ok(())
                }
            },
            P_TARGET_STAT => match reply {
                Ok(VfsReply::Info(info)) if info.kind == crate::fs::Kind::Dir => {
                    let target = self.inputs.operands().first().map_or(b"".as_slice(), KBytes::as_slice);
                    buf_to(&mut self.err, ctx, &[b"ln: '", target, b"': hard link not allowed for directory\n"])?;
                    self.failed = true;
                    self.cphase = P_DONE;
                    Ok(())
                }
                Ok(_) => {
                    self.cphase = P_CREATE;
                    Ok(())
                }
                Err(code) => {
                    let target = self.inputs.operands().first().map_or(b"".as_slice(), KBytes::as_slice);
                    buf_to(&mut self.err, ctx, &[b"ln: failed to access '", target, b"': ", fs_err::reason(code).as_bytes(), b"\n"])?;
                    self.failed = true;
                    self.cphase = P_DONE;
                    Ok(())
                }
            },
            _ => match reply {
                Ok(_) => {
                    if self.flags & F_VERBOSE != 0 {
                        let link = self.inputs.operands().get(1).map_or(b"".as_slice(), KBytes::as_slice);
                        let target = self.inputs.operands().first().map_or(b"".as_slice(), KBytes::as_slice);
                        buf_to(&mut self.out, ctx, &[b"'", link, b"' -> '", target, b"'\n"])?;
                    }
                    self.cphase = P_DONE;
                    Ok(())
                }
                Err(code) => self.create_failed(ctx, code),
            },
        }
    }
}
