use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, HostReq, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::io;
use crate::fiber::BYTE_CHUNK;
use crate::fs::{Code, Kind, Stat};
use crate::limits;
use crate::mem::MemError;
use crate::util::bytes_in;
use core::cmp::Ordering;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "ls", kind: CommandKind::Standard, flags: &["-a", "-d", "-l", "-r", "-t", "-S", "-R", "-A", "-1", "-F", "-h"], start }];

const HELP: &str = "ls - list directory contents\n\nUsage: ls [OPTION]... [FILE]...\n\nOptions:\n  -a, --all            do not ignore entries starting with .\n  -A, --almost-all     do not list . and ..\n  -d, --directory      list directories themselves, not their contents\n  -F, --classify       append indicator (one of */=>@) to entries\n  -h, --human-readable with -l, print sizes like 1K 234M 2G etc.\n  -l                   use a long listing format\n  -r, --reverse        reverse order while sorting\n  -R, --recursive      list subdirectories recursively\n  -S                   sort by file size, largest first\n  -t                   sort by time, newest first\n  -1                   list one file per line\n      --help           display this help and exit\n";

/// Hidden-entry mode: 0 = none, 1 = almost-all (`-A`), 2 = all (`-a`); `-a` wins over `-A` in any order.
#[derive(Clone, Copy)]
struct Opts { all: u8, dir: bool, classify: bool, human: bool, long: bool, reverse: bool, recursive: bool, sort: u8 }

#[inline(never)]
fn scan(ctx: &mut CmdCtx<'_>, args: &[KBytes]) -> Result<Result<(Opts, KVec<usize>), CmdPoll>, Fail> {
    let (mut o, mut i) = (Opts { all: 0, dir: false, classify: false, human: false, long: false, reverse: false, recursive: false, sort: 0 }, 0usize);
    let mut ops = KVec::new_in(ctx.live_budget());
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if w == b"--" {
            i = i.saturating_add(1);
            while i < args.len() { ops.try_push(i)?; i = i.saturating_add(1); }
            return Ok(Ok((o, ops)));
        }
        if w.starts_with(b"--") {
            let c = match w {
                b"--all" => b'a',
                b"--almost-all" => b'A',
                b"--directory" => b'd',
                b"--classify" => b'F',
                b"--human-readable" => b'h',
                b"--reverse" => b'r',
                b"--recursive" => b'R',
                _ => return Ok(Err(support::unknown_option(ctx, "ls", w)?)),
            };
            set_flag(&mut o, c);
        } else if w.len() > 1 && w.starts_with(b"-") {
            let mut p = 1usize;
            while let Some(&b) = w.get(p) {
                if !set_flag(&mut o, b) {
                    return Ok(Err(support::invalid_bundle_opt(ctx, "ls", w.get(p..).unwrap_or(b""))?));
                }
                p = p.saturating_add(1);
            }
        } else {
            ops.try_push(i)?;
        }
        i = i.saturating_add(1);
    }
    Ok(Ok((o, ops)))
}

enum StatStep {
    Wait(CmdPoll),
    Done(Result<Stat, Code>),
}

fn push_diag(diags: &mut KVec<u8>, dir_form: bool, typed: &[u8], code: Code) -> Result<(), Fail> {
    if dir_form { return support::fs_err::diag_to(diags, "ls", "access", typed, code); }
    diags.try_extend_from_slice(b"ls: ")?;
    diags.try_extend_from_slice(typed)?;
    diags.try_extend_from_slice(b": ")?;
    diags.try_extend_from_slice(support::fs_err::reason(code).as_bytes())?;
    diags.try_extend_from_slice(b"\n")?;
    Ok(())
}

fn set_flag(o: &mut Opts, c: u8) -> bool {
    match c {
        b'a' => o.all = 2,
        b'A' => if o.all == 0 { o.all = 1 },
        b'd' => o.dir = true,
        b'F' => o.classify = true,
        b'h' => o.human = true,
        b'l' => o.long = true,
        b'r' => o.reverse = true,
        b'R' => o.recursive = true,
        b'S' => o.sort = 1,
        b't' => o.sort = 2,
        b'1' => {}
        _ => return false,
    }
    true
}

/// One executed `ls`: classify operands, build the whole stdout, then write it and the diagnostics.
#[allow(dead_code)]
struct Frame {
    opts: Opts, args: KVec<KBytes>, op_idx: KVec<usize>, given: usize, phase: u8, idx: usize,
    in_flight: Option<VfsAccess>, diags: KVec<KBytes>, out: KVec<u8>,
    pos: usize, checked: bool, diag_len: usize, emitted: bool,
    cur_path: KBytes,
    listing: VfsReply,
    sub: u8, entries: KVec<Entry>, order: KVec<usize>, follow_idx: usize, now_ms: i64,
    heap_start: usize, heap_end: usize, sift: Option<usize>,
    render_idx: usize, block_started: bool,
    clock_asked: bool, clock_done: bool,
    stack: KVec<DirJob>, cur: DirJob,
    trav_entries: u64, trav_work: u64,
}

struct DirJob {
    path: KBytes,
    operand: usize,
    depth: u32,
    headed: bool,
}

#[allow(dead_code)]
impl Frame {
    fn diag(&mut self, operand: usize, path: &[u8], code: Code) -> Result<(), Fail> {
        if let Some(buf) = self.diags.as_mut_slice().get_mut(operand) {
            let start = buf.len();
            push_diag(buf, self.opts.dir, path, code)?;
            self.diag_len = self.diag_len.saturating_add(buf.len() - start);
        }
        Ok(())
    }

    fn typed_at(&self, idx: usize) -> &[u8] {
        match self.op_idx.get(idx) {
            Some(&ai) => if ai == usize::MAX { b".".as_slice() } else { self.args.get(ai).map_or(b"".as_slice(), KBytes::as_slice) },
            None => b"",
        }
    }

    fn stat_step(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>, path: &[u8], follow: bool) -> Result<StatStep, Fail> {
        loop {
            if let Some(vfs) = self.in_flight.as_mut() {
                return Ok(match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => StatStep::Wait(poll),
                    VfsPoll::Ready(reply) => {
                        self.in_flight = None;
                        StatStep::Done(match reply {
                            Ok(VfsReply::Info(stat)) => Ok(stat),
                            Ok(_) => Err(Code::Io),
                            Err(code) => Err(code),
                        })
                    }
                });
            }
            if ctx.should_yield() { return Ok(StatStep::Wait(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            match VfsAccess::stat(ctx, path, follow) {
                Ok(a) => self.in_flight = Some(a),
                Err(e) => return Err(e.into()),
            }
        }
    }

    #[inline(never)]
    fn render_step(&mut self, ctx: &mut CmdCtx<'_>) -> Result<bool, Fail> {
        let directory = self.phase == 2;
        // A long listing keeps `.` and `..` in front under `-r` and reverses only their own order.
        let pseudo = if directory && self.opts.long && self.opts.all == 2 { 2 } else { 0 };
        let len = self.order.len();
        while self.render_idx < len {
            if ctx.should_yield() { return Ok(false); }
            self.charge_order_work(ctx, 1)?;
            let pos = self.render_idx;
            self.render_idx += 1;
            let index = ord_at(&self.order, self.opts.reverse, pseudo, pos);
            if let Some(e) = index.and_then(|i| self.entries.get(i)) {
                if directory || self.opts.dir || e.followed.unwrap_or(e.node).kind != Kind::Dir {
                    ctx.charge_work(e.name.len() as u64 / BYTE_CHUNK as u64)?;
                    begin_block(&mut self.out, &mut self.emitted, &mut self.block_started)?;
                    render_entry(ctx, &self.opts, e, self.now_ms, &mut self.out)?;
                    if !ctx.fiber.out_len_ok(self.out.len() as u64) { return Err(Fail::Output); }
                }
            }
            if self.opts.dir || (directory && !self.opts.recursive) { continue; }
            let index = ord_at(&self.order, !self.opts.reverse, 0, pos);
            if let Some(e) = index.and_then(|i| self.entries.get(i)) {
                // Inside a directory, a listed entry is recursed into from its own lstat: a symlink
                // to a directory is printed, never followed. An operand keeps its target's kind.
                let dir_stat = if directory { e.node } else { e.followed.unwrap_or(e.node) };
                if e.pseudo || dir_stat.kind != Kind::Dir { continue; }
                let mut path = KBytes::new_in(ctx.live_budget());
                let (operand, depth, headed) = if directory {
                    path.try_extend_from_slice(&self.cur.path)?;
                    path.try_push(b'/')?;
                    (self.cur.operand, self.cur.depth.saturating_add(1), true)
                } else {
                    (e.operand, 0, self.opts.recursive || self.given > 1)
                };
                path.try_extend_from_slice(&e.name)?;
                ctx.charge_work(path.len() as u64 / BYTE_CHUNK as u64 + 1)?;
                self.stack.try_push(DirJob { path, operand, depth, headed })?;
            }
        }
        while !self.entries.is_empty() {
            if ctx.should_yield() { return Ok(false); }
            self.entries.pop();
        }
        self.order.clear();
        self.render_idx = 0;
        self.block_started = false;
        Ok(true)
    }

    #[inline(never)]
    fn render_directory_head(&mut self) -> Result<(), Fail> {
        if self.cur.headed || self.opts.long {
            begin_block(&mut self.out, &mut self.emitted, &mut self.block_started)?;
        }
        if self.cur.headed {
            self.out.try_extend_from_slice(&self.cur.path)?;
            self.out.try_extend_from_slice(b":\n")?;
        }
        if self.opts.long {
            self.out.try_extend_from_slice(b"total ")?;
            push_plain_u64(&mut self.out, self.entries.len() as u64)?;
            self.out.try_push(b'\n')?;
        }
        Ok(())
    }

    #[inline(never)]
    fn collect_step(&mut self, ctx: &mut CmdCtx<'_>) -> Result<bool, Fail> {
        let prefix = ctx.vfs().resolve_host_mount(&self.cur_path).map_or(&*self.cur_path, |(_, path)| path);
        while let Some((name, stat)) = match &mut self.listing {
            VfsReply::EntriesPlus(entries) => entries.as_mut_slice().get_mut(self.follow_idx).map(|(name, stat)| (name, *stat)),
            VfsReply::Entries(entries) => entries.as_mut_slice().get_mut(self.follow_idx).map(|(name, kind)| {
                let mut stat = fall_stat();
                stat.kind = *kind;
                (name, stat)
            }),
            _ => None,
        } {
            if ctx.should_yield() { return Ok(false); }
            let name = core::mem::replace(name, KBytes::new_in(ctx.live_budget()));
            // Host mounts return full guest paths; the local VFS returns bare names.
            let bare = if prefix == b"/" { name.strip_prefix(b"/") }
                else { name.strip_prefix(prefix).and_then(|tail| tail.strip_prefix(b"/")) };
            let name = match bare {
                Some(bare) => bytes_in(bare, ctx.live_budget())?,
                None => name,
            };
            let units = 1 + name.len() as u64;
            self.trav_work = self.trav_work.saturating_add(units);
            over_limit(ctx, "maxTraversalWork", self.trav_work)?;
            ctx.charge_work(units)?;
            if self.opts.all != 0 || !name.starts_with(b".") {
                self.entries.try_push(Entry { name, node: stat, followed: None, pseudo: false, operand: 0 })?;
            }
            self.follow_idx += 1;
        }
        self.listing = VfsReply::None;
        Ok(true)
    }

    #[inline(never)]
    fn read_listing(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<Option<CmdPoll>, Fail> {
        let Some(vfs) = self.in_flight.as_mut() else {
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            io::charge_path(ctx, self.cur_path.len())?;
            // The names-only host request preserves the mounted scan's work accounting.
            let plus = self.opts.long || self.opts.classify || self.opts.recursive || self.opts.sort != 0;
            self.in_flight = Some(VfsAccess::read_dir(ctx, &self.cur_path, plus)?);
            return Ok(None);
        };
        let reply = match vfs.poll(ctx, outcome)? {
            VfsPoll::Pending(poll) => return Ok(Some(poll)),
            VfsPoll::Ready(reply) => reply,
        };
        self.in_flight = None;
        let len = match &reply {
            Ok(VfsReply::EntriesPlus(list)) => list.len(),
            Ok(VfsReply::Entries(list)) => list.len(),
            _ => 0,
        };
        let code = match reply {
            Ok(list @ (VfsReply::EntriesPlus(_) | VfsReply::Entries(_))) => {
                self.trav_entries = self.trav_entries.saturating_add(len as u64);
                over_limit(ctx, "maxTraversalEntries", self.trav_entries)?;
                self.listing = list;
                self.follow_idx = 0;
                self.sub = 6;
                // `.` and `..` precede every real entry, are never sorted with them, and carry
                // synthetic metadata (an empty directory dated the epoch).
                if self.opts.all == 2 {
                    self.entries.try_push(Entry { name: bytes_in(b".", ctx.live_budget())?, node: pseudo_stat(), followed: None, pseudo: true, operand: 0 })?;
                    self.entries.try_push(Entry { name: bytes_in(b"..", ctx.live_budget())?, node: pseudo_stat(), followed: None, pseudo: true, operand: 0 })?;
                }
                return Ok(None);
            }
            Err(Code::NoSpace) => return Err(support::fs_err::fail_of(Code::NoSpace)),
            Err(code) => code,
            Ok(_) => Code::Io,
        };
        let path = core::mem::replace(&mut self.cur.path, KBytes::new_in(ctx.live_budget()));
        self.diag(self.cur.operand, &path, code)?;
        self.sub = 0;
        Ok(None)
    }

    fn charge_order_work(&mut self, ctx: &mut CmdCtx<'_>, units: u64) -> Result<(), Fail> {
        if self.phase == 2 {
            self.trav_work = self.trav_work.saturating_add(units);
            over_limit(ctx, "maxTraversalWork", self.trav_work)?;
        }
        ctx.charge_work(units)
    }

    fn order_less(&mut self, ctx: &mut CmdCtx<'_>, a: usize, b: usize) -> Result<bool, Fail> {
        let Some((a, b)) = self.order.get(a).zip(self.order.get(b)) else { return Ok(false); };
        let Some((left, right)) = self.entries.get(*a).zip(self.entries.get(*b)) else { return Ok(false); };
        let primary = if left.pseudo == right.pseudo {
            match self.opts.sort {
                1 => right.node.size.cmp(&left.node.size),
                2 => right.node.mtime_ms.cmp(&left.node.mtime_ms),
                _ => Ordering::Equal,
            }
        } else if left.pseudo {
            Ordering::Less
        } else {
            Ordering::Greater
        };
        let (order, units) = if primary == Ordering::Equal {
            (name_cmp(&left.name, &right.name).then(a.cmp(b)), 1 + left.name.len().min(right.name.len()) as u64 / BYTE_CHUNK as u64)
        } else {
            (primary, 1)
        };
        self.charge_order_work(ctx, units)?;
        Ok(order == Ordering::Less)
    }

    /// Build and drain a max heap, saving the current sift location at each checkpoint.
    /// Original indices break equal-key ties and retain the stable listing order.
    #[inline(never)]
    fn sort_step(&mut self, ctx: &mut CmdCtx<'_>) -> Result<bool, Fail> {
        if self.order.is_empty() {
            self.heap_end = self.entries.len();
            self.heap_start = self.heap_end / 2;
        }
        while self.order.len() < self.entries.len() {
            if ctx.should_yield() { return Ok(false); }
            self.charge_order_work(ctx, 1)?;
            self.order.try_push(self.order.len())?;
        }
        while self.heap_end > 1 {
            if ctx.should_yield() { return Ok(false); }
            self.charge_order_work(ctx, 1)?;
            let root = if let Some(root) = self.sift {
                root
            } else if self.heap_start > 0 {
                self.heap_start -= 1;
                self.heap_start
            } else {
                self.heap_end -= 1;
                self.order.as_mut_slice().swap(0, self.heap_end);
                0
            };
            let mut child = root * 2 + 1;
            self.sift = None;
            if child < self.heap_end {
                if child + 1 < self.heap_end && self.order_less(ctx, child, child + 1)? { child += 1; }
                if self.order_less(ctx, root, child)? {
                    self.order.as_mut_slice().swap(root, child);
                    self.sift = Some(child);
                }
            }
        }
        Ok(true)
    }

    fn run(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if self.opts.long && !self.clock_done {
                if self.clock_asked {
                    if let Some(Outcome::Clock { wall_ms, .. }) = outcome.take() { self.now_ms = wall_ms; }
                    self.clock_done = true;
                } else if ctx.grants() & crate::shell::G_REAL_CLOCK != 0 {
                    self.clock_asked = true;
                    return Ok(CmdPoll::Host(HostReq::Clock));
                } else {
                    self.clock_done = true;
                }
            }
            match self.phase {
                0 => {
                    if self.idx < self.op_idx.len() {
                        if self.diags.len() == self.idx {
                            self.diags.try_push(KBytes::new_in(ctx.live_budget()))?;
                        }
                        let p = bytes_in(self.typed_at(self.idx), ctx.live_budget())?;
                        // An operand is ordered by its own metadata, so it is always lstat'ed; a
                        // symlink's target is then stat'ed for the metadata `-l` and `-d` show.
                        let follow = self.sub == 1;
                        match self.stat_step(ctx, outcome.take(), &p, follow)? {
                            StatStep::Wait(poll) => return Ok(poll),
                            StatStep::Done(Ok(stat)) => {
                                self.sub = 0;
                                if follow {
                                    if let Some(e) = self.entries.as_mut_slice().last_mut() { e.followed = Some(stat); }
                                } else {
                                    let link = stat.kind == Kind::Symlink;
                                    self.entries.try_push(Entry { name: p, node: stat, followed: None, pseudo: false, operand: self.idx })?;
                                    if link { self.sub = 1; continue; }
                                }
                            }
                            StatStep::Done(Err(code)) => {
                                if code == Code::NoSpace { return Err(support::fs_err::fail_of(code)); }
                                self.sub = 0;
                                if follow { self.entries.pop(); }
                                self.diag(self.idx, &p, code)?;
                            }
                        }
                        self.idx = self.idx.saturating_add(1);
                        continue;
                    }
                    self.phase = 1;
                }
                1 => {
                    if !self.sort_step(ctx)? { return Ok(CmdPoll::Yield); }
                    self.phase = 5;
                }
                5 => {
                    if !self.render_step(ctx)? { return Ok(CmdPoll::Yield); }
                    self.phase = 2;
                }
                2 => {
                    if self.opts.dir { self.phase = 3; continue; }
                    match self.sub {
                        0 => {
                            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                            match self.stack.pop() {
                                None => { self.phase = 3; }
                                Some(job) => {
                                    over_limit(ctx, "maxTraversalDepth", u64::from(job.depth))?;
                                    io::charge_resolve(ctx, &job.path)?;
                                    match ctx.vfs().resolve(ctx.cwd(), &job.path) {
                                        Ok(p) => self.cur_path = p,
                                        Err(code) => {
                                            if code == Code::NoSpace { return Err(support::fs_err::fail_of(code)); }
                                            self.diag(job.operand, &job.path, code)?;
                                            continue;
                                        }
                                    }
                                    self.cur = job;
                                    self.entries.clear();
                                    self.in_flight = Some(VfsAccess::real_path(ctx, &self.cur_path)?);
                                    self.sub = 4;
                                }
                            }
                        }
                        4 => {
                            let reply = match self.in_flight.as_mut() {
                                Some(vfs) => vfs.poll(ctx, outcome.take())?,
                                None => return Err(support::fs_err::fail_of(Code::Io)),
                            };
                            match reply {
                                VfsPoll::Pending(poll) => return Ok(poll),
                                VfsPoll::Ready(Err(Code::NoSpace)) => return Err(support::fs_err::fail_of(Code::NoSpace)),
                                VfsPoll::Ready(reply) => {
                                    // Host paths are relative to their mount. Its read-dir follows
                                    // symlinks itself, so keep the guest path for routing.
                                    if let Ok(VfsReply::Path(path)) = reply {
                                        if ctx.vfs().resolve_host_mount(&self.cur_path).is_none() {
                                            self.cur_path = path;
                                        }
                                    }
                                    self.in_flight = None;
                                    self.sub = 1;
                                }
                            }
                        }
                        1 => {
                            if let Some(poll) = self.read_listing(ctx, outcome.take())? {
                                return Ok(poll);
                            }
                        }
                        6 => {
                            if !self.collect_step(ctx)? { return Ok(CmdPoll::Yield); }
                            self.sub = 5;
                        }
                        5 => {
                            if self.sort_step(ctx)? {
                                self.follow_idx = 0;
                                self.sub = 2;
                            } else {
                                return Ok(CmdPoll::Yield);
                            }
                        }
                        3 => {
                            if !self.render_step(ctx)? { return Ok(CmdPoll::Yield); }
                            self.sub = 0;
                        }
                        _ => {
                            loop {
                                if self.follow_idx >= self.entries.len() { break; }
                                let need = match self.entries.as_slice().get(self.follow_idx) {
                                    Some(e) => !e.pseudo && e.followed.is_none() && e.node.kind == Kind::Symlink && self.opts.long,
                                    None => false,
                                };
                                if !need {
                                    if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                                    self.follow_idx += 1;
                                    continue;
                                }
                                let mut p = KVec::new_in(ctx.live_budget());
                                p.try_extend_from_slice(&self.cur.path)?;
                                p.try_push(b'/')?;
                                if let Some(e) = self.entries.as_slice().get(self.follow_idx) { p.try_extend_from_slice(&e.name)?; }
                                match self.stat_step(ctx, outcome.take(), &p, true)? {
                                    StatStep::Wait(poll) => return Ok(poll),
                                    StatStep::Done(Ok(stat)) => {
                                        if let Some(e) = self.entries.as_mut_slice().get_mut(self.follow_idx) { e.followed = Some(stat); }
                                    }
                                    StatStep::Done(Err(code)) => { if code == Code::NoSpace { return Err(support::fs_err::fail_of(code)); } }
                                }
                                self.follow_idx = self.follow_idx.saturating_add(1);
                            }
                            self.render_directory_head()?;
                            self.sub = 3;
                        }
                    }
                }
                _ => {
                    let stdout = self.phase == 3;
                    if !self.checked {
                        self.checked = true;
                        let len = if stdout { self.out.len() } else { self.diag_len };
                        if !ctx.fiber.out_len_ok(len as u64) { return Err(Fail::Output); }
                    }
                    let buf = if stdout { &self.out } else if let Some(buf) = self.diags.get(self.idx) {
                        buf
                    } else {
                        return Ok(CmdPoll::Done(if self.diag_len > 0 { 2 } else { 0 }));
                    };
                    if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                    if self.pos < buf.len() {
                        let end = self.pos.saturating_add(BYTE_CHUNK).min(buf.len());
                        if let Some(s) = buf.get(self.pos..end) {
                            if stdout { ctx.stdout(s)?; } else { ctx.stderr(s)?; }
                        }
                        self.pos = end;
                        continue;
                    }
                    self.pos = 0;
                    if stdout {
                        self.phase = 4;
                        self.idx = 0;
                        self.checked = false;
                    } else {
                        self.idx += 1;
                    }
                }
            }
        }
    }
}

impl CmdFrame for Frame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        self.run(ctx, outcome)
    }
}

fn indicator(kind: Kind, mode: u32) -> Option<u8> {
    match kind {
        Kind::Dir => Some(b'/'),
        Kind::Symlink => Some(b'@'),
        Kind::File => if mode & 0o111 != 0 { Some(b'*') } else { None },
    }
}

fn fall_stat() -> Stat {
    Stat { kind: Kind::File, size: 0, mode: 0o644, mtime_ms: 0, dev: 0, ino: 0 }
}

fn push_plain_u64(out: &mut KVec<u8>, n: u64) -> Result<(), Fail> {
    let mut buf = [0u8; 20];
    out.try_extend_from_slice(support::fmt_u64(n, &mut buf))?;
    Ok(())
}

fn push_size(out: &mut KVec<u8>, size: u64, human: bool) -> Result<(), Fail> {
    let (mut n, mut frac, mut unit): (u64, Option<u8>, Option<u8>) = (size, None, None);
    if human && size >= 1024 {
        let mut div: u64 = 1024;
        let mut u = b'K';
        while u != b'E' && size >= div.saturating_mul(1024) {
            div = div.saturating_mul(1024);
            u = match u { b'K' => b'M', b'M' => b'G', b'G' => b'T', b'T' => b'P', _ => b'E' };
        }
        let (q, r) = (size / div, size % div);
        unit = Some(u);
        if u == b'E' || size < div.saturating_mul(100) {
            let r10 = r.saturating_mul(10);
            let mut t = r10 / div;
            if (r10 % div).saturating_mul(2) >= div { t = t.saturating_add(1); }
            if t >= 10 { n = q.saturating_add(1); frac = Some(b'0'); } else { n = q; frac = Some(b'0'.saturating_add(t as u8)); }
        } else {
            n = q;
            if r.saturating_mul(2) >= div { n = n.saturating_add(1); }
        }
    }
    let mut buf = [0u8; 20];
    let num = support::fmt_u64(n, &mut buf);
    let extra = frac.map_or(0, |_| 2) + unit.map_or(0, |_| 1);
    for _ in 0..5usize.saturating_sub(num.len() + extra) { out.try_push(b' ')?; }
    out.try_extend_from_slice(num)?;
    if let Some(f) = frac { out.try_push(b'.')?; out.try_push(f)?; }
    if let Some(u) = unit { out.try_push(u)?; }
    Ok(())
}

fn push_date(out: &mut KVec<u8>, ctx: &CmdCtx<'_>, mtime_ms: i64, now_ms: i64) -> Result<(), Fail> {
    let fmt: &[u8] = if now_ms.saturating_sub(mtime_ms) < 15_778_476_000 { b"%b %e %H:%M" } else { b"%b %e  %Y" };
    let mut noop = |_: u64| Ok(());
    let s = crate::format::format_strftime(fmt, mtime_ms.div_euclid(1000), None, 1024, usize::MAX, ctx.live_budget(), &mut noop).map_err(|e| match e {
        crate::format::FormatLimitKind::Mem(m) => Fail::Mem(m),
        _ => Fail::Mem(MemError::Ceiling),
    })?;
    out.try_extend_from_slice(s.as_slice())?;
    Ok(())
}

fn push_long_head(out: &mut KVec<u8>, ctx: &CmdCtx<'_>, opts: &Opts, f: &Stat, now_ms: i64) -> Result<(), Fail> {
    let mut mode = [0u8; 10];
    support::mode_fmt::mode_string(f.kind, f.mode, &mut mode);
    out.try_extend_from_slice(&mode)?;
    out.try_extend_from_slice(b" 1 user user ")?;
    push_size(out, f.size, opts.human)?;
    out.try_push(b' ')?;
    push_date(out, ctx, f.mtime_ms, now_ms)?;
    out.try_push(b' ')?;
    Ok(())
}

fn render_entry(ctx: &CmdCtx<'_>, opts: &Opts, e: &Entry, now_ms: i64, block: &mut KVec<u8>) -> Result<(), Fail> {
    if opts.long {
        let f = match e.followed {
            Some(s) => s,
            None => if e.node.kind == Kind::Symlink { fall_stat() } else { e.node },
        };
        push_long_head(block, ctx, opts, &f, now_ms)?;
    }
    block.try_extend_from_slice(&e.name)?;
    if opts.classify {
        if let Some(ind) = indicator(e.node.kind, e.node.mode) { block.try_push(ind)?; }
    }
    block.try_push(b'\n')?;
    Ok(())
}

/// Source index of the entry rendered at position `p`. `-r` reverses the listing, but the `pseudo`
/// leading entries are reversed among themselves and stay in front.
fn ord_at(order: &[usize], reverse: bool, pseudo: usize, p: usize) -> Option<usize> {
    let q = if !reverse {
        p
    } else if p < pseudo {
        pseudo - 1 - p
    } else {
        order.len().saturating_sub(1).saturating_sub(p - pseudo)
    };
    order.get(q).copied()
}

fn begin_block(out: &mut KBytes, emitted: &mut bool, started: &mut bool) -> Result<(), Fail> {
    if !*started {
        if *emitted { out.try_push(b'\n')?; }
        *started = true;
        *emitted = true;
    }
    Ok(())
}

/// The §5.1 name order shared with `find`: UTF-16 code units first, then the raw bytes. A name
/// that is not UTF-8 contributes no code unit at all, so it sorts before any valid name.
pub(crate) fn name_cmp(a: &[u8], b: &[u8]) -> Ordering {
    utf16(a).cmp(utf16(b)).then_with(|| a.cmp(b))
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    let (opts, mut op_idx) = match scan(ctx, &args)? { Ok(v) => v, Err(poll) => return Ok(poll) };
    let budget = ctx.live_budget();
    let given = op_idx.len();
    if given == 0 { op_idx.try_push(usize::MAX)?; }
    let mut frame = Frame {
        opts, args, op_idx, given, phase: 0, idx: 0, in_flight: None,
        diags: KVec::new_in(budget), out: KVec::new_in(budget),
        pos: 0, checked: false, diag_len: 0, emitted: false,
        cur_path: KBytes::new_in(budget),
        listing: VfsReply::None,
        sub: 0, entries: KVec::new_in(budget), order: KVec::new_in(budget), follow_idx: 0,
        heap_start: 0, heap_end: 0, sift: None,
        render_idx: 0, block_started: false,
        now_ms: ctx.fiber.shell.virt_ms.get() as i64, clock_asked: false, clock_done: false,
        stack: KVec::new_in(budget),
        cur: DirJob { path: KBytes::new_in(budget), operand: 0, depth: 0, headed: false },
        trav_entries: 0, trav_work: 0,
    };
    let poll = frame.run(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}



fn limit_idx(name: &str) -> usize {
    limits::index_of(name).unwrap_or(usize::MAX)
}

fn limit_val(ctx: &CmdCtx<'_>, idx: usize) -> u64 {
    if idx == usize::MAX { u64::MAX } else { ctx.limits().vals[idx] }
}

fn traversal_limit(index: usize) -> Fail {
    MemError::Limit(limits::id_of_index(index)).into()
}

fn over_limit(ctx: &CmdCtx<'_>, name: &str, val: u64) -> Result<(), Fail> {
    let i = limit_idx(name);
    if val > limit_val(ctx, i) { Err(traversal_limit(i)) } else { Ok(()) }
}

struct Entry {
    name: KBytes,
    node: Stat,
    followed: Option<Stat>,
    pseudo: bool,
    operand: usize,
}

fn pseudo_stat() -> Stat {
    Stat { kind: Kind::Dir, size: 0, mode: 0o755, mtime_ms: 0, dev: 0, ino: 0 }
}

fn utf16(name: &[u8]) -> core::str::EncodeUtf16<'_> {
    core::str::from_utf8(name).unwrap_or_default().encode_utf16()
}

