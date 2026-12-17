use super::{finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail,
            KBytes, KChunks, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::io;
use core::mem::ManuallyDrop;
use crate::fs::{Code, Kind, Stat};
use crate::{limits, mem::MemError};
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "du", kind: CommandKind::Standard, flags: &["-s", "-a", "-h", "-c", "--max-depth"], start,
}];

const HELP: &str = "du - estimate file space usage\n\nUsage: du [OPTION]... [FILE]...\n\nOptions:\n  -a          write counts for all files, not just directories\n  -h          print sizes in human readable format\n  -s          display only a total for each argument\n  -c          produce a grand total\n  --max-depth=N  print total for directory only if N or fewer levels deep\n      --help  display this help and exit\n";

// maxTraversalWork follows maxTraversalDepth in the limits table.
const TRAVERSAL_WORK: usize = limits::I_TRAVERSAL_DEPTH + 1;

struct Dir {
    label: KBytes,
    children: KVec<(KBytes, Stat)>,
    pending: usize,
    built: usize,
    sum: u64,
}

// read_dir_plus gives full paths on mounts and bare names on local volumes.
fn bare(path: &[u8]) -> &[u8] {
    path.rsplit(|&c| c == b'/').next().unwrap_or_default()
}

impl Dir {
    fn less(&self, a: usize, b: usize) -> bool {
        let Some(((x, left), (y, right))) = self.children.get(a).zip(self.children.get(b)) else {
            return false;
        };
        for (a, b) in x.iter().zip(y.iter()) {
            let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
            if a != b { return a < b; }
        }
        (x.len(), left.ino) < (y.len(), right.ino)
    }

    // One sift per step, bounded by the number of bits in a child index.
    fn sift(&mut self, mut i: usize) {
        loop {
            let mut j = 2 * i + 1;
            if self.less(j + 1, j) { j += 1; }
            if !self.less(j, i) { break; }
            self.children.swap(i, j);
            i = j;
        }
    }
}

#[inline(never)]
fn check(ctx: &CmdCtx<'_>, index: usize, n: u64) -> Result<(), Fail> {
    if n > ctx.limits().vals.get(index).copied().unwrap_or(0) {
        return Err(MemError::Limit(limits::id_of_index(index)).into());
    }
    Ok(())
}

impl Du {
    // A completed subtree contributes exactly once, independently of visibility.
    #[inline(never)]
    fn fold(&mut self, ctx: &CmdCtx<'_>, bytes: u64, directory: bool) -> Result<(), Fail> {
        let level = self.stack.len();
        let sum = self.stack.last_mut().map_or(&mut self.total, |parent| &mut parent.sum);
        *sum = sum.saturating_add(bytes);
        let show = if directory {
            level as i64 <= self.depth && (level == 0 || !self.summary)
        } else {
            !self.summary && (level == 0 || self.all)
        };
        if show { self.emit(ctx, bytes)?; }
        Ok(())
    }

    #[inline(never)]
    fn visit(&mut self, ctx: &mut CmdCtx<'_>, kind: Kind, size: u64) -> Result<(), Fail> {
        if kind == Kind::Dir {
            io::charge_resolve(ctx, &self.label)?;
            self.access = Some(VfsAccess::read_dir(ctx, &self.label, true)?);
            Ok(())
        } else {
            self.fold(ctx, size, false)
        }
    }
}

struct Du {
    stack: KVec<ManuallyDrop<Dir>>,
    entries: u64,
    work: u64,
    args: KVec<KBytes>,
    scan: usize,
    flag: usize,
    literal: bool,
    roots: usize,
    next: usize,
    summary: bool,
    all: bool,
    human: bool,
    count: bool,
    depth: i64,
    label: KBytes,
    access: Option<VfsAccess>,
    total: u64,
    errors: KBytes,
    out: KChunks,
    written: u64,
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    let b = ctx.live_budget();
    finish_frame(ctx, Frame(ManuallyDrop::new(Du {
        stack: KVec::new_in(b), entries: 0, work: 0,
        args, scan: 0, flag: 1, literal: false, roots: 0, next: 0,
        summary: false, all: false, human: false, count: false, depth: i64::MAX,
        label: KBytes::new_in(b), access: None, total: 0, errors: KBytes::new_in(b), out: KChunks::new_in(b), written: 0,
    })))
}

impl Du {
    fn emit(&mut self, ctx: &CmdCtx<'_>, size: u64) -> Result<(), Fail> {
        let mut buf = [0; 20];
        let mut tail = [b'.', b'0', 0, b'\t'];
        let mut n = size;
        if !self.human {
            n = size.div_ceil(1024).max(1);
        } else if size >= 1024 {
            // At most six binary units. Round once on the original remainder.
            let unit = (63 - size.leading_zeros()) / 10;
            let shift = unit * 10;
            tail[2] = b" KMGTPE".get(unit as usize).copied().unwrap_or(b'E');
            let scale = 1u64 << shift;
            let tenths = ((size & (scale - 1)) * 10 + scale / 2) >> shift;
            n = (size >> shift) + tenths / 10;
            tail[1] += (tenths % 10) as u8;
        }
        let digits = support::fmt_u64(n, &mut buf);
        let suffix: &[u8] = if tail[2] == 0 { b"\t" } else { &tail };
        let len = digits.len() + suffix.len() + self.label.len() + 1;
        ctx.fiber.charge_work((len as u64).div_ceil(crate::fiber::BYTE_CHUNK as u64))?;
        support::check_out_len(ctx, "du", self.out.len().saturating_add(len as u64))?;
        for part in [digits, suffix, &self.label, b"\n"] { self.out.try_append(part)?; }
        Ok(())
    }
}

// The fibre releases a suspended frame on cancellation or failed boxing.
// Normal completion and errors must release the same buffers here.
struct Frame(ManuallyDrop<Du>);

impl CmdFrame for Frame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let result = self.0.run(ctx, outcome);
        if matches!(result, Ok(CmdPoll::Done(_)) | Err(_)) { self.release(); }
        result
    }

    fn release(&mut self) {
        let du = &mut *self.0;
        du.access = None;
        du.args.release();
        du.label.release();
        du.errors.release();
        du.out.release();
        for dir in &mut du.stack { dir.label.release(); dir.children.release(); }
        du.stack.release();
    }
}

impl Du {
    #[inline(never)]
    fn run(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        while let Some(arg) = self.args.get(self.scan) {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let w = arg.as_slice();
            if self.literal || !w.starts_with(b"-") || w == b"-" {
                // Move each operand to the consumed prefix, retaining argument order.
                self.args.swap(self.roots, self.scan);
                self.roots += 1;
            } else if w == b"--" {
                self.literal = true;
            } else if let Some(rest) = w.strip_prefix(b"--max-depth") {
                let value = match rest {
                    [b'=', value @ ..] => value,
                    [] => {
                        self.scan += 1;
                        let Some(value) = self.args.get(self.scan) else {
                            return support::usage_error(ctx, "du", b"option '--max-depth' requires an argument", 1);
                        };
                        value.as_slice()
                    }
                    _ => return support::unknown_option(ctx, "du", w),
                };
                self.depth = support::parse_js_int(value).unwrap_or(-1);
            } else if w.starts_with(b"--") {
                return support::unknown_option(ctx, "du", w);
            } else if let Some(rest) = w.get(self.flag..) {
                match rest.first() {
                    Some(b's') => self.summary = true,
                    Some(b'a') => self.all = true,
                    Some(b'h') => self.human = true,
                    Some(b'c') => self.count = true,
                    _ => return support::invalid_bundle_opt(ctx, "du", rest),
                }
                self.flag += 1;
                if self.flag < w.len() { continue; }
                self.flag = 1;
            }
            self.scan += 1;
        }
        loop {
            if let Some(access) = &mut self.access {
                let result = match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => return Ok(p),
                    VfsPoll::Ready(r) => r,
                };
                self.access = None;
                match result {
                    Ok(VfsReply::Info(s)) => self.visit(ctx, s.kind, s.size)?,
                    Ok(VfsReply::EntriesPlus(children)) => {
                        self.entries = self.entries.saturating_add(children.len() as u64);
                        check(ctx, limits::I_TRAVERSAL_ENTRIES, self.entries)?;
                        if !children.is_empty() {
                            check(ctx, limits::I_TRAVERSAL_DEPTH, self.stack.len() as u64 + 1)?;
                        }
                        let b = ctx.live_budget();
                        self.stack.try_reserve(1)?;
                        self.stack.try_push(ManuallyDrop::new(Dir {
                            label: core::mem::replace(&mut self.label, KBytes::new_in(b)),
                            pending: children.len() / 2, built: 0, children, sum: 0,
                        }))?;
                    }
                    Err(Code::NoSpace) => return Err(support::fs_err::fail_of(Code::NoSpace)),
                    other => {
                        support::fs_err::diag_to(&mut self.errors, "du", "access", &self.label, other.err().unwrap_or(Code::Io))?;
                    }
                }
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            if self.access.is_some() { continue; }
            if let Some(frame) = self.stack.last_mut() {
                let dir = &mut **frame;
                let height = dir.children.len().checked_ilog2().unwrap_or(0);
                if let Some((name, meta)) = dir.children.get_mut(dir.built) {
                    // Charge for the name and the heap height before indexing.
                    let units = 1 + name.len() as u64 + 2 * u64::from(height);
                    self.work = self.work.saturating_add(units);
                    check(ctx, TRAVERSAL_WORK, self.work)?;
                    ctx.charge_work(units)?;
                    // Reuse the unused inode field of the private listing for a stable
                    // tie-break. No additional allocation or persistent VFS mutation.
                    meta.ino = dir.built as u64;
                    dir.built += 1;
                    continue;
                }
                // Build the min-heap bottom up, then consume in stable folded order.
                if dir.pending > 0 {
                    dir.pending -= 1;
                    dir.sift(dir.pending);
                    continue;
                }
                if !dir.children.is_empty() {
                    let (name, stat) = dir.children.swap_remove(0);
                    dir.sift(0);
                    self.label.clear();
                    if dir.label.as_slice() != b"." {
                        self.label.try_extend_from_slice(&dir.label)?;
                        self.label.try_push(b'/')?;
                    }
                    self.label.try_extend_from_slice(bare(&name))?;
                    self.visit(ctx, stat.kind, stat.size)?;
                } else if let Some(done) = self.stack.pop() {
                    let done = ManuallyDrop::into_inner(done);
                    self.label = done.label;
                    self.fold(ctx, done.sum, true)?;
                }
                continue;
            }
            if self.next >= self.roots.max(1) { break; }
            let path = self.args.get_mut(self.next).filter(|_| self.roots != 0);
            self.label = match path {
                Some(word) => core::mem::replace(word, KBytes::new_in(ctx.live_budget())),
                None => bytes_in(b".", ctx.live_budget())?,
            };
            io::charge_resolve(ctx, &self.label)?;
            self.access = Some(VfsAccess::stat(ctx, &self.label, false)?);
            self.next += 1;
        }
        if self.count {
            self.count = false;
            self.label = bytes_in(b"total", ctx.live_budget())?;
            self.emit(ctx, self.total)?;
        }
        match support::flush_chunks(ctx, &self.out, &mut self.written)? {
            CmdPoll::Done(_) if !self.errors.is_empty() => {
                support::write_stderr_parts(ctx, &[&self.errors])?;
                Ok(CmdPoll::Done(1))
            }
            p => Ok(p),
        }
    }
}
