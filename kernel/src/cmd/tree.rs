// Display-order directory walk (L9c S4).
use super::{
    finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBytes,
    KChunks, KVec, Outcome, VfsAccess, VfsPoll, VfsReply,
};
use crate::fiber::io;
use crate::fs::{Code, Kind};
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "tree", kind: CommandKind::Standard, flags: &["-a", "-d", "-f", "-L"], start,
}];

const HELP: &str = "tree - list contents of directories in a tree-like format\n\nUsage: tree [OPTION]... [DIRECTORY]...\n\nOptions:\n  -a          include hidden files\n  -d          list directories only\n  -L LEVEL    limit depth of directory tree\n  -f          print full path prefix for each file\n      --help  display this help and exit\n";

struct Tree {
    args: KVec<KBytes>,
    roots: KVec<usize>,
    next: usize,
    flag: usize,
    literal: bool,
    all: bool,
    dirs_only: bool,
    full: bool,
    levels: i64,
    pending: Option<VfsAccess>,
    dirs: u64,
    files: u64,
    status: i32,
    out: KChunks,
    written: u64,
    flushing: bool,
}

fn start(ctx: &mut CmdCtx<'_>, mut args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    let b = ctx.live_budget();
    args.try_push(bytes_in(b".", b)?)?;
    finish_frame(ctx, Tree {
        args, roots: KVec::new_in(b), next: 0, flag: 0, literal: false,
        all: false, dirs_only: false, full: false, levels: i64::MAX,
        pending: None, dirs: 0, files: 0, status: 0,
        out: KChunks::new_in(b), written: 0, flushing: false,
    })
}

impl Tree {
    fn summary(&mut self) -> Result<(), Fail> {
        let mut buf = [0; 20];
        self.out.try_append(b"\n")?;
        self.out.try_append(support::fmt_u64(self.dirs, &mut buf))?;
        self.out.try_append(if self.dirs == 1 { b" directory" } else { b" directories" })?;
        if !self.dirs_only {
            self.out.try_append(b", ")?;
            self.out.try_append(support::fmt_u64(self.files, &mut buf))?;
            self.out.try_append(if self.files == 1 { b" file" } else { b" files" })?;
        }
        self.out.try_append(b"\n")?;
        self.flushing = true;
        Ok(())
    }
}

impl CmdFrame for Tree {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        while !self.flushing {
            if outcome.is_none() && ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let end = self.args.len() - 1;
            if self.next < end {
                let Some(word) = self.args.get(self.next) else { break };
                if self.literal || word.len() < 2 || !word.starts_with(b"-") {
                    self.roots.try_push(self.next)?;
                } else if word.as_slice() == b"--" {
                    self.literal = true;
                } else if word.starts_with(b"--") {
                    return support::unknown_option(ctx, "tree", word);
                } else if let Some(rest) = word.get(self.flag.max(1)..) {
                    match rest.split_first() {
                        Some((b'a', _)) => self.all = true,
                        Some((b'd', _)) => self.dirs_only = true,
                        Some((b'f', _)) => self.full = true,
                        Some((b'L', tail)) => {
                            let val = if tail.is_empty() {
                                self.next += 1;
                                if self.next == end {
                                    return support::usage_error(ctx, "tree", b"option requires an argument -- 'L'", 1);
                                }
                                support::slice_loc(&self.args, Some((self.next, 0)))
                            } else { tail };
                            io::charge_path(ctx, val.len())?;
                            self.levels = support::parse_js_int(val).unwrap_or(1);
                            self.flag = word.len();
                        }
                        Some(_) => return support::invalid_bundle_opt(ctx, "tree", rest),
                        None => {}
                    }
                    self.flag = self.flag.max(1) + 1;
                    if self.flag < word.len() { continue; }
                    self.flag = 0;
                }
                self.next += 1;
                continue;
            }
            if self.roots.is_empty() { self.roots.try_push(end)?; }
            let Some(root) = self.roots.get(self.next - end).and_then(|&i| self.args.get(i)) else {
                self.summary()?;
                break;
            };
            if let Some(access) = &mut self.pending {
                let reply = match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => return Ok(p),
                    VfsPoll::Ready(r) => r,
                };
                self.pending = None;
                self.next += 1;
                match reply {
                    Ok(VfsReply::Info(stat)) => {
                        support::check_out_len(ctx, "tree", self.out.len() + root.len() as u64 + 1)?;
                        self.out.try_append(root)?;
                        self.out.try_append(b"\n")?;
                        if stat.kind == Kind::File { self.files += 1; }
                    }
                    Err(Code::NoSpace) => return Err(support::fs_err::fail_of(Code::NoSpace)),
                    other => {
                        let code = other.err().unwrap_or(Code::Io);
                        support::write_stderr_parts(ctx, &[b"tree: ", root, b": ", support::fs_err::reason(code).as_bytes(), b"\n"])?;
                        self.status = 1;
                    }
                }
            } else {
                io::charge_resolve(ctx, root)?;
                self.pending = Some(VfsAccess::stat(ctx, root, false)?);
            }
        }
        support::check_out_len(ctx, "tree", self.out.len())?;
        match support::flush_chunks(ctx, &self.out, &mut self.written)? {
            CmdPoll::Done(_) => Ok(CmdPoll::Done(self.status)),
            p => Ok(p),
        }
    }
}
