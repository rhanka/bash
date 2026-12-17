use super::{finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail,
            KBytes, KChunks, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::io;
use crate::fs::{Code, Kind, Stat};
use crate::{limits, mem::MemError};
use core::mem::ManuallyDrop;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "du", kind: CommandKind::Standard, flags: &["-s", "-a", "-h", "-c", "--max-depth"], start,
}];

const HELP: &str = "du - estimate file space usage\n\nUsage: du [OPTION]... [FILE]...\n\nOptions:\n  -a          write counts for all files, not just directories\n  -h          print sizes in human readable format\n  -s          display only a total for each argument\n  -c          produce a grand total\n  --max-depth=N  print total for directory only if N or fewer levels deep\n      --help  display this help and exit\n";

// maxTraversalWork follows maxTraversalDepth in the limits table.
const TRAVERSAL_WORK: usize = limits::I_TRAVERSAL_DEPTH + 1;

struct Dir {
    prefix: usize,
    children: KVec<(KBytes, Stat)>,
    pending: usize,
    built: usize,
    sum: u64,
}

// read_dir_plus gives full paths on mounts and bare names on local volumes.
fn bare(path: &[u8]) -> &[u8] {
    path.rsplit(|&c| c == b'/').next().unwrap_or_default()
}

// Printable ASCII primary order from localeCompare. Place punctuation
// between control whitespace and digits. Case breaks ties only after the full name.
fn weight(c: u8) -> u8 {
    const PUNCT: &[u8] = br#" _-,;:!?.'"()[]{}@*/\&#%`^+<=>|~$"#;
    if c == b' ' || c.is_ascii_punctuation() {
        return 14 + PUNCT.iter().position(|&p| p == c).unwrap_or(0) as u8;
    }
    c.to_ascii_lowercase()
}

impl Dir {
    fn less(&self, a: usize, b: usize) -> bool {
        let Some(((x, left), (y, right))) = self.children.get(a).zip(self.children.get(b)) else {
            return false;
        };
        // Skip C0 controls and DEL except for the five whitespace controls.
        let significant = |&&c: &&u8| !matches!(c, 0..=8 | 14..=31 | 127);
        let mut ys = y.iter().filter(significant);
        let mut case = core::cmp::Ordering::Equal;
        for &a in x.iter().filter(significant) {
            let Some(&b) = ys.next() else { return false };
            if a == b { continue; }
            let primary = weight(a).cmp(&weight(b));
            if !primary.is_eq() { return primary.is_lt(); }
            case = case.then(b.cmp(&a)); // lowercase first
        }
        ys.next().is_some() || case.then(left.ino.cmp(&right.ino)).is_lt()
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
    // A file adds to the current subtree, a completed directory to its parent.
    #[inline(never)]
    fn fold(&mut self, ctx: &mut CmdCtx<'_>, size: u64, dir: bool) -> Result<(), Fail> {
        let sum = self.stack.last_mut().map_or(&mut self.total, |parent| &mut parent.sum);
        *sum = sum.saturating_add(size);
        let root = self.stack.is_empty();
        let show = if self.summary { dir && root }
            else if dir { self.stack.len() as i64 <= self.depth }
            else { root || self.all };
        if show {
            let label = self.label.get(self.empty_root as usize..).unwrap_or_default();
            Self::emit(ctx, &mut self.out, size, self.human, label)?;
        }
        Ok(())
    }

    // VfsAccess normalizes the request independently of the displayed label.
    #[inline(never)]
    fn visit(&mut self, ctx: &mut CmdCtx<'_>, kind: Option<Kind>, size: u64) -> Result<(), Fail> {
        let path = &self.label;
        io::charge_resolve(ctx, path)?;
        self.access = Some(match kind {
            None => VfsAccess::stat(ctx, path, false)?,
            // Only operand links need a follow check. Keep the link's own size
            // across a suspended lookup without reading the target's contents.
            Some(Kind::Symlink) if self.stack.is_empty() => {
                self.link_size = size;
                VfsAccess::exists(ctx, path)?
            }
            Some(Kind::Dir) => VfsAccess::read_dir(ctx, path, true)?,
            _ => return self.fold(ctx, size, false),
        });
        Ok(())
    }
}

struct Du {
    stack: KVec<Dir>,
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
    empty_root: bool,
    label: KBytes,
    access: Option<VfsAccess>,
    link_size: u64,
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
        empty_root: false, label: KBytes::new_in(b),
        access: None, link_size: 0, total: 0, errors: KBytes::new_in(b), out: KChunks::new_in(b), written: 0,
    })))
}

impl Du {
    fn emit(ctx: &mut CmdCtx<'_>, out: &mut KChunks, size: u64, human: bool, label: &[u8]) -> Result<(), Fail> {
        let mut buf = [0; 20];
        let mut tail = [b'.', b'0', 0, b'\t'];
        let mut n = size;
        if !human {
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
        let len = digits.len() + suffix.len() + label.len() + 1;
        io::charge_path(ctx, len)?;
        support::check_out_len(ctx, "du", out.len().saturating_add(len as u64))?;
        for part in [digits, suffix, label, b"\n"] { out.try_append(part)?; }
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
            if self.literal || !matches!(w, [b'-', _, ..]) {
                // Move operands into the consumed prefix, retaining argument order.
                self.args.swap(self.roots, self.scan);
                self.roots += 1;
            } else if let [b'-', b'-', long @ ..] = w {
                if long.is_empty() {
                    self.literal = true;
                } else {
                    let value = if long == b"max-depth" {
                        self.scan += 1;
                        let Some(value) = self.args.get(self.scan) else {
                            return support::usage_error(ctx, "du", b"option '--max-depth' requires an argument", 1);
                        };
                        value.as_slice()
                    } else if let Some(value) = long.strip_prefix(b"max-depth=") {
                        value
                    } else {
                        return support::unknown_option(ctx, "du", w);
                    };
                    self.depth = support::parse_js_int(value).unwrap_or(-1);
                }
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
                    Ok(VfsReply::Info(s)) => self.visit(ctx, Some(s.kind), s.size)?,
                    Ok(VfsReply::Flag(true)) => self.fold(ctx, self.link_size, false)?,
                    Ok(VfsReply::EntriesPlus(children)) => {
                        self.entries = self.entries.saturating_add(children.len() as u64);
                        check(ctx, limits::I_TRAVERSAL_ENTRIES, self.entries)?;
                        if !children.is_empty() {
                            check(ctx, limits::I_TRAVERSAL_DEPTH, self.stack.len() as u64 + 1)?;
                        }
                        if !self.empty_root && self.label.as_slice() == b"." { self.label.clear(); }
                        self.stack.try_push(Dir {
                            prefix: self.label.len(),
                            pending: children.len() / 2, built: 0, children, sum: 0,
                        })?;
                    }
                    Err(Code::NoSpace) => return Err(support::fs_err::fail_of(Code::NoSpace)),
                    other => {
                        support::fs_err::diag_to(&mut self.errors, "du", "access", &self.label, other.err().unwrap_or(Code::NotFound))?;
                    }
                }
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            if self.access.is_some() { continue; }
            if let Some(dir) = self.stack.last_mut() {
                let height = dir.children.len().checked_ilog2().unwrap_or(0);
                if let Some((name, meta)) = dir.children.get_mut(dir.built) {
                    // Charge for the name and the heap height before indexing.
                    let units = 1 + name.len() as u64 + 2 * u64::from(height);
                    self.work = self.work.saturating_add(units);
                    check(ctx, TRAVERSAL_WORK, self.work)?;
                    ctx.charge_work(units)?;
                    // Keep listing order on full ties without a second allocation.
                    // Only this private copy of the unused inode field changes.
                    meta.ino = dir.built as u64;
                    dir.built += 1;
                    continue;
                }
                // Build the min-heap bottom up, then consume in display order.
                if dir.pending > 0 {
                    dir.pending -= 1;
                    dir.sift(dir.pending);
                    continue;
                }
                if !dir.children.is_empty() {
                    let (name, stat) = dir.children.swap_remove(0);
                    dir.sift(0);
                    self.label.truncate(dir.prefix);
                    if dir.prefix != 0 { self.label.try_push(b'/')?; }
                    self.label.try_extend_from_slice(bare(&name))?;
                    self.visit(ctx, Some(stat.kind), stat.size)?;
                } else if let Some(done) = self.stack.pop() {
                    self.label.truncate(done.prefix);
                    if done.prefix == 0 { self.label.try_push(b'.')?; }
                    self.fold(ctx, done.sum, true)?;
                }
                continue;
            }
            if self.next >= self.roots.max(1) { break; }
            let path = self.args.get(self.next).filter(|_| self.roots != 0);
            self.label.clear();
            self.label.try_extend_from_slice(path.map_or(&b"."[..], |arg| arg.as_slice()))?;
            // Resolve '' and its children as . and ./name, hiding the initial dot
            // only on output. A literal dot still has bare children and a dot total.
            self.empty_root = self.label.is_empty();
            if self.empty_root { self.label.try_push(b'.')?; }
            self.visit(ctx, None, 0)?;
            self.next += 1;
        }
        if self.count {
            self.count = false;
            Self::emit(ctx, &mut self.out, self.total, self.human, b"total")?;
        }
        let mut poll = support::flush_chunks(ctx, &self.out, &mut self.written)?;
        if let CmdPoll::Done(code) = &mut poll {
            if !self.errors.is_empty() {
                support::write_stderr_parts(ctx, &[&self.errors])?;
                *code = 1;
            }
        }
        Ok(poll)
    }
}
