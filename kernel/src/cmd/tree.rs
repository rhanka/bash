// Display-order directory walk (L9c S4).
use super::{
    finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBytes,
    KChunks, KVec, Outcome, VfsAccess, VfsPoll, VfsReply,
};
use crate::fiber::io;
use crate::fs::{Code, Kind};
use crate::{limits, mem::MemError};
use core::mem::ManuallyDrop;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "tree", kind: CommandKind::Standard, flags: &["-a", "-d", "-f", "-L"], start,
}];

const HELP: &str = "tree - list contents of directories in a tree-like format\n\nUsage: tree [OPTION]... [DIRECTORY]...\n\nOptions:\n  -a          include hidden files\n  -d          list directories only\n  -L LEVEL    limit depth of directory tree\n  -f          print full path prefix for each file\n      --help  display this help and exit\n";

struct Directory {
    path: KBytes,
    entries: KVec<(KBytes, Kind)>,
    scan: usize,
    build: usize,
    sift: Option<usize>,
    order: KVec<usize>,
}

impl Directory {
    // A min-heap keeps the next display index at the front. Break folded
    // ties by original position so identical keys retain VFS order.
    fn less(&self, i: usize, j: usize) -> bool {
        let Some((&a, &b)) = self.order.get(i).zip(self.order.get(j)) else { return false };
        let Some((left, right)) = self.entries.get(a).zip(self.entries.get(b)) else { return false };
        left.0.iter().map(u8::to_ascii_lowercase)
            .cmp(right.0.iter().map(u8::to_ascii_lowercase))
            .then(a.cmp(&b)).is_lt()
    }

    // One level per tick, both during heap construction and after extraction.
    fn sift_step(&mut self) -> bool {
        let parent = if let Some(p) = self.sift.take() {
            p
        } else if self.build > 0 {
            self.build -= 1;
            self.build
        } else {
            return false;
        };
        let mut child = parent * 2 + 1;
        if child < self.order.len() {
            if self.less(child + 1, child) { child += 1; }
            if self.less(child, parent) {
                self.order.as_mut_slice().swap(child, parent);
                self.sift = Some(child);
            }
        }
        true
    }
}

fn check(ctx: &CmdCtx<'_>, index: usize, value: u64) -> Result<(), Fail> {
    if value > ctx.limits().vals[index] {
        return Err(MemError::Limit(limits::id_of_index(index)).into());
    }
    Ok(())
}

impl Tree {
    fn pop_dir(&mut self) {
        if let Some(mut dir) = self.stack.pop() {
            dir.path.release();
            dir.entries.release();
            dir.order.release();
        }
    }

    // Keep the listing in its VFS buffer. Only visible indices participate in
    // connector selection, but every examined name consumes the traversal budget.
    #[inline(never)]
    fn walk(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let depth = self.stack.len();
        let Some(dir) = self.stack.last_mut() else { return Ok(()) };
        let dir = &mut **dir;
        let units = dir.entries.get(dir.scan).map_or(1, |(name, _)| 1 + name.len() as u64);
        self.work = self.work.saturating_add(units);
        check(ctx, self.work_index, self.work)?;
        ctx.charge_work(units)?;
        if let Some((name, kind)) = dir.entries.get(dir.scan) {
            if (self.all || !name.starts_with(b".")) && (!self.dirs_only || *kind == Kind::Dir) {
                dir.order.try_push(dir.scan)?;
            }
            dir.build = dir.order.len() / 2;
            dir.scan += 1;
            return Ok(());
        }

        if dir.sift_step() { return Ok(()); }
        if dir.order.is_empty() {
            // Drain even a completely filtered listing one entry per tick.
            if dir.entries.is_empty() {
                self.pop_dir();
                self.prefix.truncate(self.prefix.len().saturating_sub(4));
            } else {
                dir.entries.truncate(dir.entries.len() - 1);
            }
            return Ok(());
        }
        let index = dir.order.swap_remove(0);
        dir.sift = Some(0);
        let last = dir.order.is_empty();
        let Some((name, kind)) = dir.entries.get(index) else { return Ok(()) };
        let descend = *kind == Kind::Dir && !self.link && (depth as i64) < self.levels;
        if *kind == Kind::Dir { self.dirs += 1; } else { self.files += 1; }
        io::charge_path(ctx, dir.path.len() + name.len())?;
        let base = dir.path.len();
        if !dir.path.ends_with(b"/") { dir.path.try_push(b'/')?; }
        dir.path.try_extend_from_slice(name)?;
        let label = if self.full { &dir.path } else { name };
        let bytes = self.prefix.len() as u64 + 5 + label.len() as u64;
        support::check_out_len(ctx, "tree", self.out.len() + bytes)?;
        self.out.try_append(&self.prefix)?;
        self.out.try_append(if last { b"`-- " } else { b"|-- " })?;
        self.out.try_append(label)?;
        self.out.try_append(b"\n")?;
        if descend {
            check(ctx, limits::I_TRAVERSAL_DEPTH, depth as u64)?;
            self.pending = Some(VfsAccess::read_dir(ctx, &dir.path, false)?);
        }
        dir.path.truncate(base);
        Ok(())
    }
}

struct Tree {
    stack: KVec<ManuallyDrop<Directory>>,
    prefix: KBytes,
    link: bool,
    seen: u64,
    work: u64,
    work_index: usize,
    args: KVec<KBytes>,
    roots: usize,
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

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    let b = ctx.live_budget();
    finish_frame(ctx, ManuallyDrop::new(Tree {
        stack: KVec::new_in(b), prefix: KBytes::new_in(b), link: false, seen: 0, work: 0,
        work_index: limits::index_of("maxTraversalWork").ok_or(MemError::Ceiling)?,
        args, roots: 0, next: 0, flag: 1, literal: false,
        all: false, dirs_only: false, full: false, levels: i64::MAX,
        pending: None, dirs: 0, files: 0, status: 0,
        out: KChunks::new_in(b), written: 0, flushing: false,
    }))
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

// As in find, avoid a new frame destructor. The VM calls release for
// cancellation and failed suspension. Normal terminal polls release here.
impl CmdFrame for ManuallyDrop<Tree> {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let poll = self.run(ctx, outcome);
        if matches!(poll, Err(_) | Ok(CmdPoll::Done(_))) { self.release(); }
        poll
    }

    fn release(&mut self) {
        while !self.stack.is_empty() { self.pop_dir(); }
        self.stack.release();
        self.prefix.release();
        self.args.release();
        self.pending = None;
        self.out.release();
    }
}

impl Tree {
    fn run(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        while !self.flushing {
            if outcome.is_none() && ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let end = self.args.len();
            if self.next < end {
                let Some(word) = self.args.get(self.next) else { break };
                if self.literal || word.len() < 2 || !word.starts_with(b"-") {
                    // Compact operands into the already scanned part of argv.
                    self.args.swap(self.roots, self.next);
                    self.roots += 1;
                } else if word.as_slice() == b"--" {
                    self.literal = true;
                } else if word.starts_with(b"--") {
                    return support::unknown_option(ctx, "tree", word);
                } else if let Some(rest) = word.get(self.flag..) {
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
                    self.flag += 1;
                    if self.flag < word.len() { continue; }
                    self.flag = 1;
                }
                self.next += 1;
                continue;
            }
            if self.pending.is_none() && !self.stack.is_empty() {
                self.walk(ctx)?;
                continue;
            }
            let n = self.next - end;
            let root = if self.roots == 0 { b".".as_slice() } else { support::slice_loc(&self.args, Some((n, 0))) };
            if let Some(access) = &mut self.pending {
                let reply = match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => return Ok(p),
                    VfsPoll::Ready(r) => r,
                };
                let reading = matches!(access.req, super::Req::ReadDir(_));
                if !reading { self.next += 1; }
                let root = if reading { access.a.as_slice() } else { root };
                match reply {
                    Ok(VfsReply::Info(stat)) => {
                        support::check_out_len(ctx, "tree", self.out.len() + root.len() as u64 + 1)?;
                        self.out.try_append(root)?;
                        self.out.try_append(b"\n")?;
                        self.link = stat.kind == Kind::Symlink;
                        if stat.kind == Kind::File {
                            self.files += 1;
                        } else if self.levels > 0 {
                            // Reuse the normalized operand of the completed lstat.
                            access.req = super::Req::ReadDir(false);
                            continue;
                        }
                    }
                    Ok(VfsReply::Entries(entries)) => {
                        self.seen = self.seen.saturating_add(entries.len() as u64);
                        check(ctx, limits::I_TRAVERSAL_ENTRIES, self.seen)?;
                        if let Some(parent) = self.stack.last() {
                            self.prefix.try_extend_from_slice(if parent.order.is_empty() { b"    " } else { b"|   " })?;
                        }
                        // Reserve before transferring ownership into the manually released stack.
                        self.stack.try_reserve(1)?;
                        self.stack.try_push(ManuallyDrop::new(Directory {
                            path: core::mem::replace(&mut access.a, KBytes::new_in(ctx.live_budget())),
                            entries, scan: 0, build: 0, sift: None, order: KVec::new_in(ctx.live_budget()),
                        }))?;
                    }
                    Err(Code::NoSpace) => return Err(support::fs_err::fail_of(Code::NoSpace)),
                    other => {
                        let code = other.err().unwrap_or(Code::Io);
                        support::write_stderr_parts(ctx, &[b"tree: ", root, b": ", support::fs_err::reason(code).as_bytes(), b"\n"])?;
                        self.status = 1;
                    }
                }
                self.pending = None;
            } else if n < self.roots.max(1) {
                io::charge_resolve(ctx, root)?;
                self.pending = Some(VfsAccess::stat(ctx, root, false)?);
            } else {
                self.summary()?;
            }
        }
        support::check_out_len(ctx, "tree", self.out.len())?;
        match support::flush_chunks(ctx, &self.out, &mut self.written)? {
            CmdPoll::Done(_) => Ok(CmdPoll::Done(self.status)),
            p => Ok(p),
        }
    }
}
