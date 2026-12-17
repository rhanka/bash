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
    entries: KVec<(KBytes, Kind)>,
    scan: usize,
    build: usize,
    sift: Option<usize>,
    order: KVec<usize>,
}

// Primary weights for the oracle's ASCII locale order. Keep digits and
// non-ASCII bytes in byte order. Zero marks ignorable control characters.
const WEIGHT: [u8; 256] = {
    let mut weights = [0; 256];
    let mut i = 0;
    while i < weights.len() {
        let c = i as u8;
        if !c.is_ascii_control() { weights[i] = c.to_ascii_lowercase(); }
        i += 1;
    }
    let punctuation = b"\t\n\x0b\x0c\r _-,;:!?.'\"()[]{}@*/\\&#%\x60^+<=>|~$";
    i = 0;
    while i < punctuation.len() {
        weights[punctuation[i] as usize] = i as u8 + 1;
        i += 1;
    }
    weights
};

impl Directory {
    // Only use case once the entire primary key ties. Remember the first
    // case difference during the scan so long common prefixes are read once.
    fn greater(&self, i: usize, j: usize) -> bool {
        let Some((&a, &b)) = self.order.get(i).zip(self.order.get(j)) else { return false };
        let Some((left, right)) = self.entries.get(a).zip(self.entries.get(b)) else { return false };
        let significant = |&&c: &&u8| WEIGHT[c as usize] != 0;
        let mut right = right.0.iter().filter(significant);
        let mut case = core::cmp::Ordering::Equal;
        for &x in left.0.iter().filter(significant) {
            let Some(&y) = right.next() else { return true };
            let primary = WEIGHT[x as usize].cmp(&WEIGHT[y as usize]);
            if !primary.is_eq() { return primary.is_gt(); }
            case = case.then(y.cmp(&x)); // lowercase first
        }
        right.next().is_none() && case.then(a.cmp(&b)).is_gt()
    }

    // One level per tick, both during heap construction and after extraction.
    #[inline(never)]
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
            if self.greater(child + 1, child) { child += 1; }
            if self.greater(child, parent) {
                self.order.swap(child, parent);
                self.sift = Some(child);
            }
        }
        true
    }
}

#[inline(never)]
fn check(ctx: &CmdCtx<'_>, index: usize, value: u64) -> Result<(), MemError> {
    if value > ctx.limits().vals[index] {
        return Err(MemError::Limit(limits::id_of_index(index)));
    }
    Ok(())
}

fn ascend(path: &mut KBytes) {
    let len = path.iter().rposition(|&c| c == b'/').unwrap_or(0).max(1);
    path.truncate(len);
}

impl Tree {
    // Use one index for all levels. A zero-length name ends a directory
    // on the pending stack, so the next item determines the connector.
    #[inline(never)]
    fn walk(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let dir = &mut self.dir;
        let units = dir.entries.get(dir.scan).map_or(1, |(name, _)| 1 + name.len() as u64);
        self.work = self.work.saturating_add(units);
        check(ctx, self.work_index, self.work)?;
        ctx.charge_work(units)?;
        if let Some((name, kind)) = dir.entries.get(dir.scan) {
            if !matches!(name.as_slice(), b"" | b"." | b"..") && !name.contains(&b'/')
                && (self.all || !name.starts_with(b".")) && (!self.dirs_only || *kind == Kind::Dir) {
                dir.order.try_push(dir.scan)?;
            }
            dir.build = dir.order.len() / 2;
            dir.scan += 1;
            return Ok(());
        }

        if dir.sift_step() { return Ok(()); }
        if let Some(mut index) = dir.order.pop() {
            if let Some(front) = dir.order.first_mut() {
                core::mem::swap(front, &mut index);
                dir.sift = Some(0);
            }
            if let Some(entry) = dir.entries.get_mut(index) {
                let name = core::mem::replace(&mut entry.0, KBytes::new_in(ctx.live_budget()));
                self.stack.try_push((name, entry.1))?;
            }
            return Ok(());
        }
        if !dir.entries.is_empty() {
            dir.entries.truncate(dir.entries.len() - 1);
            return Ok(());
        }
        let Some((name, kind)) = self.stack.pop() else { return Ok(()) };
        let Some(access) = &mut self.pending else { return Err(MemError::Ceiling.into()) };
        let path = &mut access.a;
        if name.is_empty() {
            if self.stack.is_empty() {
                self.pending = None;
                self.next += 1;
                self.walking = false;
                return Ok(());
            }
            self.prefix.truncate(self.prefix.len().saturating_sub(4));
            ascend(path);
            return Ok(());
        }
        let last = self.stack.last().is_some_and(|e| e.0.is_empty());
        let depth = self.prefix.len() / 4 + 1;
        let descend = kind == Kind::Dir && !self.link && depth < self.levels;
        if kind == Kind::Dir { self.dirs += 1; } else { self.files += 1; }
        io::charge_path(ctx, path.len() + name.len())?;
        let base = path.len();
        if base > 1 { path.try_push(b'/')?; }
        path.try_extend_from_slice(&name)?;
        let label = if self.full { &*path } else { &name };
        let bytes = self.prefix.len() as u64 + 5 + label.len() as u64;
        support::check_out_len(ctx, "tree", self.out.len() + bytes)?;
        append(&mut self.out, &[&self.prefix, if last { b"`-- " } else { b"|-- " }, label, b"\n"])?;
        if descend {
            check(ctx, limits::I_TRAVERSAL_DEPTH, depth as u64)?;
            // The completed read_dir is idle. Reuse its guest path for the next directory.
            self.walking = false;
        } else {
            path.truncate(base);
        }
        Ok(())
    }
}

struct Tree {
    dir: Directory,
    stack: KVec<(KBytes, Kind)>,
    prefix: KBytes,
    walking: bool,
    link: bool,
    seen: u64,
    work: u64,
    work_index: usize,
    args: KVec<KBytes>,
    roots: usize,
    child_offset: usize,
    next: usize,
    flag: usize,
    literal: bool,
    all: bool,
    dirs_only: bool,
    full: bool,
    levels: usize,
    pending: Option<VfsAccess>,
    dirs: usize,
    files: usize,
    status: i32,
    out: KChunks,
    written: u64,
    flushing: bool,
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    let b = ctx.live_budget();
    finish_frame(ctx, ManuallyDrop::new(Tree {
        dir: Directory {
            entries: KVec::new_in(b), order: KVec::new_in(b),
            scan: 0, build: 0, sift: None,
        },
        stack: KVec::new_in(b), prefix: KBytes::new_in(b), walking: false, link: false, seen: 0, work: 0,
        work_index: limits::index_of("maxTraversalWork").ok_or(MemError::Ceiling)?,
        args, roots: 0, child_offset: 0, next: 0, flag: 1, literal: false,
        all: false, dirs_only: false, full: false, levels: usize::MAX,
        pending: None, dirs: 0, files: 0, status: 0,
        out: KChunks::new_in(b), written: 0, flushing: false,
    }))
}

#[inline(never)]
fn append(out: &mut KChunks, parts: &[&[u8]]) -> Result<(), MemError> {
    for part in parts { out.try_append(part)?; }
    Ok(())
}

impl Tree {
    #[inline(never)]
    fn summary(&mut self) -> Result<(), MemError> {
        let mut buf = [0; 20];
        append(&mut self.out, &[b"\n", support::fmt_u64(self.dirs as u64, &mut buf),
            if self.dirs == 1 { b" directory" } else { b" directories" }])?;
        if !self.dirs_only {
            append(&mut self.out, &[b", ", support::fmt_u64(self.files as u64, &mut buf),
                if self.files == 1 { b" file" } else { b" files" }])?;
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
        self.dir.entries.release();
        self.dir.order.release();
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
                if self.literal || word.len() < 2 || word.first() != Some(&b'-') {
                    // Compact operands into the already scanned part of argv.
                    self.args.swap(self.roots, self.next);
                    self.roots += 1;
                } else if word.get(1) == Some(&b'-') {
                    if word.len() > 2 { return support::unknown_option(ctx, "tree", word); }
                    self.literal = true;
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
                            self.levels = support::parse_js_int(val).unwrap_or(1).clamp(0, u32::MAX as i64) as usize;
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
            if self.walking {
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
                match reply {
                    Ok(VfsReply::Info(stat)) => {
                        // Keep the operand current through both probes and the entire walk.
                        self.link = matches!(access.req, super::Req::Stat(true));
                        if stat.kind == Kind::Symlink && !self.link {
                            access.req = super::Req::Stat(true);
                            continue;
                        }
                        support::check_out_len(ctx, "tree", self.out.len() + root.len() as u64 + 1)?;
                        append(&mut self.out, &[root, b"\n"])?;
                        if stat.kind == Kind::File {
                            self.files += 1;
                        } else if self.levels > 0 {
                            // Reuse the normalized operand of the completed stat.
                            self.child_offset = access.a.len() + usize::from(access.a.len() > 1);
                            access.req = super::Req::ReadDir(false);
                            continue;
                        }
                    }
                    Ok(VfsReply::Entries(entries)) => {
                        self.seen = self.seen.saturating_add(entries.len() as u64);
                        check(ctx, limits::I_TRAVERSAL_ENTRIES, self.seen)?;
                        if let Some((next, _)) = self.stack.last() {
                            self.prefix.try_extend_from_slice(if next.is_empty() { b"    " } else { b"|   " })?;
                        }
                        self.stack.try_push((KBytes::new_in(ctx.live_budget()), Kind::Dir))?;
                        self.dir.entries = entries;
                        self.dir.scan = 0;
                        self.walking = true;
                        continue;
                    }
                    Err(Code::NoSpace) => return Err(support::fs_err::fail_of(Code::NoSpace)),
                    other => {
                        let code = match other.err().unwrap_or(Code::Io) {
                            Code::LinkLoop => Code::NotFound,
                            code => code,
                        };
                        let nested = !self.stack.is_empty();
                        let suffix = if nested { access.a.get(self.child_offset..).unwrap_or(b"") } else { b"" };
                        let slash = if nested && !root.ends_with(b"/") { b"/".as_slice() } else { b"" };
                        support::write_stderr_parts(ctx, &[b"tree: ", root, slash, suffix, b": ",
                            support::fs_err::reason(code).as_bytes(), b"\n"])?;
                        self.status = 1;
                        if nested {
                            // No child frame was pushed. Resume at the next sibling.
                            ascend(&mut access.a);
                            self.walking = true;
                            continue;
                        }
                    }
                }
                self.pending = None;
                self.next += 1;
            } else if n < self.roots.max(1) {
                io::charge_resolve(ctx, root)?;
                self.pending = Some(VfsAccess::stat(ctx, root, false)?);
            } else {
                self.summary()?;
            }
        }
        support::check_out_len(ctx, "tree", self.out.len())?;
        let mut poll = support::flush_chunks(ctx, &self.out, &mut self.written)?;
        if let CmdPoll::Done(status) = &mut poll { *status = self.status; }
        Ok(poll)
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        fiber::{Fiber, Opts, Step},
        fs::{Op, Vfs},
        mem::{testing, Budget, KRc, LimitId},
        shell::{Config, Shell},
    };

    #[test]
    fn tree_under_one_unit_of_fuel() -> Result<(), &'static str> {
        const CEILING: u64 = 1 << 30;
        testing::reset(CEILING);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "budget")?;
        let fs = Vfs::create(1 << 20, LimitId(30)).map_err(|_| "volume")?;
        fs.op(Op::Mkdir { path: b"/d/b/n", recursive: true, mode: None }).map_err(|_| "mkdir")?;
        for file in ["/d/a", "/d/.dot", "/d/b/aa", "/d/b/n/leaf", "/d/ZZ", "/d/z"] {
            fs.op(Op::WriteFile {
                path: file.as_bytes(), data: b"\0\xff", offset: None, truncate: true, mode: None, mtime_ms: None,
            }).map_err(|_| "write")?;
        }
        let fs = KRc::try_new_in(fs, &meta).map_err(|_| "volume handle")?;
        let config = Config { profile: 1, env: &[(b"PATH", b"/usr/bin:/bin", true)], cwd: Some(b"/"), ..Config::default() };
        let shell = Shell::create(fs, &config, CEILING).map_err(|_| "shell")?;
        let shell = KRc::try_new_in(shell, &meta).map_err(|_| "shell handle")?;
        let opts = Opts { script: b"tree d", ..Opts::default() };
        let mut fiber = Fiber::spawn(shell, None, &opts).map_err(|_| "spawn")?;
        let expected = b"d\n|-- a\n|-- b\n|   |-- aa\n|   `-- n\n|       `-- leaf\n|-- z\n`-- ZZ\n\n2 directories, 5 files\n";
        for _ in 0..10_000 {
            match fiber.run(1) {
                Step::OutOfFuel => continue,
                Step::Host { .. } => return Err("unexpected host request"),
                Step::Done(r) => {
                    if r.exit != 0 || !fiber.stderr_chunk(256).is_empty() { return Err("tree failed"); }
                    if fiber.stdout_chunk(256) != expected { return Err("07-tree display mismatch"); }
                    return Ok(());
                }
            }
        }
        Err("one-unit execution did not complete")
    }
}
