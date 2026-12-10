use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, HostReq, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::io;
use crate::fiber::BYTE_CHUNK;
use crate::fs::{Code, Kind, Stat};
use crate::limits;
use crate::mem::{KMap, MemError};
use crate::util::bytes_in;
use core::cmp::Ordering;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "ls", kind: CommandKind::Standard, flags: &["-a", "-d", "-l", "-r", "-t", "-S", "-R", "-A", "-1", "-F", "-h"], start }];

const HELP: &str = "ls - list directory contents\n\nUsage: ls [OPTION]... [FILE]...\n\nOptions:\n  -a, --all            do not ignore entries starting with .\n  -A, --almost-all     do not list . and ..\n  -d, --directory      list directories themselves, not their contents\n  -F, --classify       append indicator (one of */=>@) to entries\n  -h, --human-readable with -l, print sizes like 1K 234M 2G etc.\n  -l                   use a long listing format\n  -r, --reverse        reverse order while sorting\n  -R, --recursive      list subdirectories recursively\n  -S                   sort by file size, largest first\n  -t                   sort by time, newest first\n  -1                   list one file per line\n      --help           display this help and exit\n";

/// Hidden-entry mode: 0 = none, 1 = almost-all (`-A`), 2 = all (`-a`); the later flag wins.
#[derive(Clone, Copy)]
struct Opts { all: u8, dir: bool, classify: bool, human: bool, long: bool, reverse: bool, recursive: bool, sort: u8 }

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
            match w {
                b"--all" => o.all = 2,
                b"--almost-all" => o.all = 1,
                b"--directory" => o.dir = true,
                b"--classify" => o.classify = true,
                b"--human-readable" => o.human = true,
                b"--reverse" => o.reverse = true,
                b"--recursive" => o.recursive = true,
                _ => return Ok(Err(support::unknown_option(ctx, "ls", w)?)),
            }
        } else if w.len() > 1 && w.starts_with(b"-") {
            let mut p = 1usize;
            while let Some(&b) = w.get(p) {
                match b {
                    b'a' => o.all = 2,
                    b'A' => o.all = 1,
                    b'd' => o.dir = true,
                    b'F' => o.classify = true,
                    b'h' => o.human = true,
                    b'l' => o.long = true,
                    b'r' => o.reverse = true,
                    b'R' => o.recursive = true,
                    b'S' => o.sort = 1,
                    b't' => o.sort = 2,
                    b'1' => {}
                    _ => return Ok(Err(support::invalid_bundle_opt(ctx, "ls", w.get(p..).unwrap_or(b""))?)),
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

struct Item { typed: KBytes, stat: Stat, own: Option<Stat> }

fn push_diag(diags: &mut KVec<u8>, dir_form: bool, typed: &[u8], code: Code) -> Result<(), Fail> {
    if dir_form {
        diags.try_extend_from_slice(b"ls: cannot access '")?;
        diags.try_extend_from_slice(typed)?;
        diags.try_extend_from_slice(b"': ")?;
    } else {
        diags.try_extend_from_slice(b"ls: ")?;
        diags.try_extend_from_slice(typed)?;
        diags.try_extend_from_slice(b": ")?;
    }
    diags.try_extend_from_slice(support::fs_err::reason(code).as_bytes())?;
    diags.try_extend_from_slice(b"\n")?;
    Ok(())
}

/// One executed `ls`: classify operands, build the whole stdout, then write it and the diagnostics.
#[allow(dead_code)]
struct Frame {
    opts: Opts, ops: KVec<KBytes>, given: usize, phase: u8, idx: usize,
    in_flight: Option<VfsAccess>, items: KVec<Item>, diags: KVec<u8>, out: KVec<u8>,
    pos: usize, checked: bool, fail2: bool, emitted: bool,
    files_idx: KVec<usize>, dirs_idx: KVec<usize>, all_idx: KVec<usize>,
    build_idx: usize, cur_idx: usize, cur_path: KBytes, listing: Option<Listing>,
    sub: u8, entries: KVec<Entry>, follow_idx: usize, now_ms: i64,
    clock_asked: bool, clock_done: bool,
    stack: KVec<DirJob>, cur_display: KBytes, cur_fs: KBytes,
    cur_depth: u32, cur_headed: bool, cur_stat: Stat,
    trav_entries: u64, trav_work: u64,
}

struct DirJob {
    display: KBytes,
    fs: KBytes,
    depth: u32,
    headed: bool,
    dir_stat: Stat,
}

#[allow(dead_code)]
impl Frame {
    fn append_block(&mut self, block: &[u8]) -> Result<(), Fail> {
        if block.is_empty() { return Ok(()); }
        if self.emitted { self.out.try_push(b'\n')?; }
        self.out.try_extend_from_slice(block)?;
        self.emitted = true;
        Ok(())
    }

    fn typed_at(&self, idx: usize) -> &[u8] {
        self.ops.get(idx).map_or(b"".as_slice(), KBytes::as_slice)
    }

    fn run(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if self.opts.long && !self.clock_done {
                if self.clock_asked {
                    if let Some(Outcome::Clock { wall_ms, .. }) = outcome.take() { self.now_ms = wall_ms as i64; }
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
                    if let Some(vfs) = self.in_flight.as_mut() {
                        match vfs.poll(ctx, outcome.take())? {
                            VfsPoll::Pending(poll) => return Ok(poll),
                            VfsPoll::Ready(reply) => {
                                self.in_flight = None;
                                match reply {
                                    Ok(VfsReply::Info(stat)) => {
                                        let typed = bytes_in(self.typed_at(self.idx), ctx.live_budget())?;
                                        self.items.try_push(Item { typed, stat, own: None })?;
                                    }
                                    Ok(_) => { self.fail2 = true; push_diag(&mut self.diags, self.opts.dir, self.ops.get(self.idx).map_or(b"".as_slice(), KBytes::as_slice), Code::Io)?; }
                                    Err(code) => {
                                        if code == Code::NoSpace { return Err(support::fs_err::fail_of(code)); }
                                        self.fail2 = true;
                                        push_diag(&mut self.diags, self.opts.dir, self.ops.get(self.idx).map_or(b"".as_slice(), KBytes::as_slice), code)?;
                                    }
                                }
                                self.idx = self.idx.saturating_add(1);
                            }
                        }
                        continue;
                    }
                    if self.idx < self.ops.len() {
                        if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                        ctx.charge_work(1)?;
                        let op = self.typed_at(self.idx);
                        match VfsAccess::stat(ctx, op, true) { Ok(a) => self.in_flight = Some(a), Err(e) => return Err(e.into()) }
                        continue;
                    }
                    self.phase = if self.opts.classify { 1 } else { 2 };
                    self.idx = 0;
                }
                1 => {
                    if let Some(vfs) = self.in_flight.as_mut() {
                        match vfs.poll(ctx, outcome.take())? {
                            VfsPoll::Pending(poll) => return Ok(poll),
                            VfsPoll::Ready(reply) => {
                                self.in_flight = None;
                                match reply {
                                    Ok(VfsReply::Info(stat)) => {
                                        if let Some(it) = self.items.as_mut_slice().get_mut(self.idx) { it.own = Some(stat); }
                                    }
                                    Ok(_) => {}
                                    Err(code) => { if code == Code::NoSpace { return Err(support::fs_err::fail_of(code)); } }
                                }
                                self.idx = self.idx.saturating_add(1);
                            }
                        }
                        continue;
                    }
                    if self.idx < self.items.len() {
                        if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                        ctx.charge_work(1)?;
                        let typed = self.items.get(self.idx).map_or(b"".as_slice(), |it| it.typed.as_slice());
                        match VfsAccess::stat(ctx, typed, false) { Ok(a) => self.in_flight = Some(a), Err(e) => return Err(e.into()) }
                        continue;
                    }
                    self.phase = 2;
                }
                2 => {
                    for i in 0..self.items.len() {
                        let s = self.items.get(i).map_or(Kind::File, |it| it.stat.kind);
                        if s == Kind::Dir { self.dirs_idx.try_push(i)?; } else { self.files_idx.try_push(i)?; }
                        self.all_idx.try_push(i)?;
                    }
                    let items = &self.items;
                    let sort = self.opts.sort;
                    let by_key = |a: &usize, b: &usize| item_cmp(sort, items, *a, *b);
                    self.files_idx.as_mut_slice().sort_unstable_by(by_key);
                    self.dirs_idx.as_mut_slice().sort_unstable_by(by_key);
                    self.all_idx.as_mut_slice().sort_unstable_by(by_key);
                    if self.opts.reverse {
                        self.files_idx.as_mut_slice().reverse();
                        self.dirs_idx.as_mut_slice().reverse();
                        self.all_idx.as_mut_slice().reverse();
                    }
                    let mut block = KVec::new_in(ctx.live_budget());
                    let list: &[usize] = if self.opts.dir { &self.all_idx } else { &self.files_idx };
                    for &i in list {
                        if let Some(it) = self.items.get(i) { render_item(ctx, &self.opts, it, self.now_ms, &mut block)?; }
                    }
                    self.append_block(&block)?;
                    if self.opts.recursive && !self.opts.dir {
                        for &i in self.dirs_idx.as_slice().iter().rev() {
                            let (typed, st) = match self.items.get(i) {
                                Some(it) => (it.typed.as_slice(), it.stat),
                                None => (b"".as_slice(), pseudo_stat()),
                            };
                            let display = bytes_in(typed, ctx.live_budget())?;
                            let fs = bytes_in(typed, ctx.live_budget())?;
                            self.stack.try_push(DirJob { display, fs, depth: 0, headed: true, dir_stat: st })?;
                        }
                    }
                    self.phase = 3;
                }
                3 => {
                    if self.opts.dir { self.phase = 4; continue; }
                    match self.sub {
                        0 => {
                            let job: Option<DirJob> = if self.opts.recursive {
                                self.stack.pop()
                            } else if self.build_idx < self.dirs_idx.len() {
                                let item_idx = self.dirs_idx.get(self.build_idx).copied().unwrap_or(0);
                                self.build_idx = self.build_idx.saturating_add(1);
                                self.cur_idx = item_idx;
                                match self.items.get(item_idx) {
                                    Some(it) => {
                                        let display = bytes_in(&it.typed, ctx.live_budget())?;
                                        let fs = bytes_in(&it.typed, ctx.live_budget())?;
                                        Some(DirJob { display, fs, depth: 0, headed: self.given > 1, dir_stat: it.stat })
                                    }
                                    None => None,
                                }
                            } else {
                                None
                            };
                            match job {
                                None => { self.phase = 4; }
                                Some(job) => {
                                    let depth_idx = limit_idx("maxTraversalDepth");
                                    if u64::from(job.depth) > limit_val(ctx, depth_idx) { return Err(traversal_limit(depth_idx)); }
                                    io::charge_resolve(ctx, &job.fs)?;
                                    match ctx.vfs().resolve(ctx.cwd(), &job.fs) {
                                        Ok(p) => self.cur_path = p,
                                        Err(code) => {
                                            if code == Code::NoSpace { return Err(support::fs_err::fail_of(code)); }
                                            self.fail2 = true;
                                            push_diag(&mut self.diags, false, &job.display, code)?;
                                            continue;
                                        }
                                    }
                                    self.cur_display = job.display;
                                    self.cur_fs = job.fs;
                                    self.cur_depth = job.depth;
                                    self.cur_headed = job.headed;
                                    self.cur_stat = job.dir_stat;
                                    let mut listing = Listing::new(ctx, self.opts.all);
                                    listing.collect = true;
                                    self.listing = Some(listing);
                                    self.sub = 1;
                                }
                            }
                        }
                        1 => {
                            let poll = match self.listing.as_mut() {
                                Some(listing) => listing.resume(ctx, &self.cur_path, outcome.take()),
                                None => Ok(CmdPoll::Done(0)),
                            }?;
                            match poll {
                                CmdPoll::Yield => return Ok(CmdPoll::Yield),
                                CmdPoll::Host(req) => return Ok(CmdPoll::Host(req)),
                                CmdPoll::Done(_) => {
                                    if let Some(listing) = self.listing.take() {
                                        if let Some(code) = listing.err {
                                            if code == Code::NoSpace { return Err(support::fs_err::fail_of(code)); }
                                            self.fail2 = true;
                                            push_diag(&mut self.diags, false, &self.cur_display, code)?;
                                            self.sub = 0;
                                        } else {
                                            self.trav_entries = self.trav_entries.saturating_add(listing.scanned_count);
                                            let eidx = limit_idx("maxTraversalEntries");
                                            if self.trav_entries > limit_val(ctx, eidx) { return Err(traversal_limit(eidx)); }
                                            self.trav_work = self.trav_work.saturating_add(listing.work);
                                            let widx = limit_idx("maxTraversalWork");
                                            if self.trav_work > limit_val(ctx, widx) { return Err(traversal_limit(widx)); }
                                            let dir_stat = self.cur_stat;
                                            self.entries = listing.collected;
                                            for e in self.entries.as_mut_slice().iter_mut() {
                                                if e.pseudo { e.node = dir_stat; e.followed = Some(dir_stat); }
                                            }
                                            self.entries.as_mut_slice().sort_unstable_by(|x, y| entry_cmp(self.opts.sort, x, y));
                                            if self.opts.reverse { self.entries.as_mut_slice().reverse(); }
                                            self.follow_idx = 0;
                                            self.sub = 2;
                                        }
                                    } else {
                                        self.sub = 0;
                                    }
                                }
                            }
                        }
                        _ => {
                            if let Some(vfs) = self.in_flight.as_mut() {
                                match vfs.poll(ctx, outcome.take())? {
                                    VfsPoll::Pending(poll) => return Ok(poll),
                                    VfsPoll::Ready(reply) => {
                                        self.in_flight = None;
                                        match reply {
                                            Ok(VfsReply::Info(stat)) => {
                                                if let Some(e) = self.entries.as_mut_slice().get_mut(self.follow_idx) { e.followed = Some(stat); }
                                            }
                                            Ok(_) => {}
                                            Err(code) => { if code == Code::NoSpace { return Err(support::fs_err::fail_of(code)); } }
                                        }
                                        self.follow_idx = self.follow_idx.saturating_add(1);
                                    }
                                }
                                continue;
                            }
                            loop {
                                if self.follow_idx >= self.entries.len() { break; }
                                let need = match self.entries.as_slice().get(self.follow_idx) {
                                    Some(e) => !e.pseudo && e.followed.is_none() && (self.opts.long || (self.opts.recursive && e.node.kind == Kind::Symlink)),
                                    None => false,
                                };
                                if !need { self.follow_idx = self.follow_idx.saturating_add(1); continue; }
                                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                                ctx.charge_work(1)?;
                                let mut p = KVec::new_in(ctx.live_budget());
                                p.try_extend_from_slice(&self.cur_fs)?;
                                p.try_push(b'/')?;
                                if let Some(e) = self.entries.as_slice().get(self.follow_idx) { p.try_extend_from_slice(&e.name)?; }
                                match VfsAccess::stat(ctx, &p, true) { Ok(a) => self.in_flight = Some(a), Err(e) => return Err(e.into()) }
                                break;
                            }
                            if self.follow_idx < self.entries.len() { continue; }
                            let mut block = KVec::new_in(ctx.live_budget());
                            if self.cur_headed {
                                block.try_extend_from_slice(&self.cur_display)?;
                                block.try_extend_from_slice(b":\n")?;
                            }
                            if self.opts.long {
                                block.try_extend_from_slice(b"total ")?;
                                push_plain_u64(&mut block, self.entries.len() as u64)?;
                                block.try_push(b'\n')?;
                            }
                            for e in self.entries.as_slice() { render_entry(ctx, &self.opts, e, self.now_ms, &mut block)?; }
                            self.append_block(&block)?;
                            if self.opts.recursive {
                                let mut jobs: KVec<DirJob> = KVec::new_in(ctx.live_budget());
                                for e in self.entries.as_slice() {
                                    if e.pseudo { continue; }
                                    let is_dir = match e.node.kind {
                                        Kind::Dir => true,
                                        Kind::Symlink => e.followed.map_or(false, |s| s.kind == Kind::Dir),
                                        Kind::File => false,
                                    };
                                    if !is_dir { continue; }
                                    let mut display = KVec::new_in(ctx.live_budget());
                                    display.try_extend_from_slice(&self.cur_display)?;
                                    display.try_push(b'/')?;
                                    display.try_extend_from_slice(&e.name)?;
                                    let mut fs = KVec::new_in(ctx.live_budget());
                                    fs.try_extend_from_slice(&self.cur_fs)?;
                                    fs.try_push(b'/')?;
                                    fs.try_extend_from_slice(&e.name)?;
                                    jobs.try_push(DirJob { display, fs, depth: self.cur_depth.saturating_add(1), headed: true, dir_stat: e.followed.unwrap_or(e.node) })?;
                                }
                                for i in (0..jobs.len()).rev() {
                                    if let Some(slot) = jobs.as_mut_slice().get_mut(i) {
                                        let job = core::mem::replace(slot, DirJob { display: KBytes::new_in(ctx.live_budget()), fs: KBytes::new_in(ctx.live_budget()), depth: 0, headed: false, dir_stat: pseudo_stat() });
                                        self.stack.try_push(job)?;
                                    }
                                }
                            }
                            self.entries.clear();
                            self.sub = 0;
                        }
                    }
                }
                4 => {
                    if !self.checked { self.checked = true; if !ctx.fiber.out_len_ok(self.out.len() as u64) { return Err(Fail::Output); } }
                    if self.pos < self.out.len() {
                        if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                        let end = self.pos.saturating_add(BYTE_CHUNK).min(self.out.len());
                        if let Some(s) = self.out.get(self.pos..end) { ctx.stdout(s)?; }
                        self.pos = end;
                        continue;
                    }
                    self.phase = 5;
                }
                _ => {
                    if !self.checked { self.checked = true; if !ctx.fiber.out_len_ok(self.diags.len() as u64) { return Err(Fail::Output); } }
                    if self.pos < self.diags.len() {
                        if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                        let end = self.pos.saturating_add(BYTE_CHUNK).min(self.diags.len());
                        if let Some(s) = self.diags.get(self.pos..end) { ctx.stderr(s)?; }
                        self.pos = end;
                        continue;
                    }
                    return Ok(CmdPoll::Done(if self.fail2 { 2 } else { 0 }));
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

fn push_size(out: &mut KVec<u8>, ctx: &CmdCtx<'_>, size: u64, human: bool) -> Result<(), Fail> {
    let mut tmp = KVec::new_in(ctx.live_budget());
    if human && size >= 1024 {
        let mut v = size as f64;
        let mut unit = b'K';
        loop {
            v /= 1024.0;
            if v < 1024.0 || unit == b'E' { break; }
            unit = match unit { b'K' => b'M', b'M' => b'G', b'G' => b'T', b'T' => b'P', _ => b'E' };
        }
        let prec = if v < 100.0 { 1 } else { 0 };
        let s = crate::num::fmt_f64_fixed(v, prec, ctx.live_budget()).map_err(|e| match e {
            crate::num::FloatFmtError::Mem(m) => Fail::Mem(m),
            _ => Fail::Mem(MemError::Ceiling),
        })?;
        tmp.try_extend_from_slice(s.as_bytes())?;
        tmp.try_push(unit)?;
    } else {
        push_plain_u64(&mut tmp, size)?;
    }
    for _ in 0..5usize.saturating_sub(tmp.len()) { out.try_push(b' ')?; }
    out.try_extend_from_slice(&tmp)?;
    Ok(())
}

fn push_padded(out: &mut KVec<u8>, n: u64, width: usize) -> Result<(), Fail> {
    let mut buf = [0u8; 20];
    let digits = support::fmt_u64(n, &mut buf);
    for _ in digits.len()..width { out.try_push(b'0')?; }
    out.try_extend_from_slice(digits)?;
    Ok(())
}

fn push_date(out: &mut KVec<u8>, mtime_ms: i64, now_ms: i64) -> Result<(), Fail> {
    let c = crate::format::civil_from_timestamp(mtime_ms.div_euclid(1000), 0);
    const MONTHS: [&[u8]; 12] = [b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov", b"Dec"];
    out.try_extend_from_slice(MONTHS.get(usize::from(c.month.saturating_sub(1) % 12)).copied().unwrap_or(b"Jan"))?;
    out.try_push(b' ')?;
    if c.day < 10 { out.try_push(b' ')?; }
    push_plain_u64(out, u64::from(c.day))?;
    if now_ms.saturating_sub(mtime_ms) < 15_778_476_000 {
        out.try_push(b' ')?;
        push_padded(out, u64::from(c.hour), 2)?;
        out.try_push(b':')?;
        push_padded(out, u64::from(c.minute), 2)?;
    } else {
        out.try_extend_from_slice(b"  ")?;
        if (0..=9999).contains(&c.year) {
            push_padded(out, c.year as u64, 4)?;
        } else if c.year < 0 {
            out.try_push(b'-')?;
            push_padded(out, c.year.unsigned_abs(), 6)?;
        } else {
            out.try_push(b'+')?;
            push_padded(out, c.year as u64, 6)?;
        }
    }
    Ok(())
}

fn push_long_head(out: &mut KVec<u8>, ctx: &CmdCtx<'_>, opts: &Opts, f: &Stat, now_ms: i64) -> Result<(), Fail> {
    let mut mode = [0u8; 10];
    support::mode_fmt::mode_string(f.kind, f.mode, &mut mode);
    out.try_extend_from_slice(&mode)?;
    out.try_extend_from_slice(b" 1 user user ")?;
    push_size(out, ctx, f.size, opts.human)?;
    out.try_push(b' ')?;
    push_date(out, f.mtime_ms, now_ms)?;
    out.try_push(b' ')?;
    Ok(())
}

fn render_entry(ctx: &CmdCtx<'_>, opts: &Opts, e: &Entry, now_ms: i64, block: &mut KVec<u8>) -> Result<(), Fail> {
    if opts.long {
        let f = e.followed.unwrap_or_else(fall_stat);
        push_long_head(block, ctx, opts, &f, now_ms)?;
    }
    block.try_extend_from_slice(&e.name)?;
    if opts.classify {
        if let Some(ind) = indicator(e.node.kind, e.node.mode) { block.try_push(ind)?; }
    }
    block.try_push(b'\n')?;
    Ok(())
}

fn render_item(ctx: &CmdCtx<'_>, opts: &Opts, it: &Item, now_ms: i64, block: &mut KVec<u8>) -> Result<(), Fail> {
    if opts.long { push_long_head(block, ctx, opts, &it.stat, now_ms)?; }
    block.try_extend_from_slice(&it.typed)?;
    if opts.classify {
        let own = it.own.unwrap_or(it.stat);
        if let Some(ind) = indicator(own.kind, own.mode) { block.try_push(ind)?; }
    }
    block.try_push(b'\n')?;
    Ok(())
}

fn item_cmp(sort: u8, items: &[Item], a: usize, b: usize) -> Ordering {
    let (ia, ib) = (items.get(a), items.get(b));
    let name = name_cmp(ia.map_or(b"".as_slice(), |it| it.typed.as_slice()), ib.map_or(b"".as_slice(), |it| it.typed.as_slice()));
    match sort {
        1 => ib.map_or(0, |it| it.stat.size).cmp(&ia.map_or(0, |it| it.stat.size)).then(name),
        2 => ib.map_or(0, |it| it.stat.mtime_ms).cmp(&ia.map_or(0, |it| it.stat.mtime_ms)).then(name),
        _ => name,
    }
}

fn entry_cmp(sort: u8, a: &Entry, b: &Entry) -> Ordering {
    let name = name_cmp(&a.name, &b.name);
    match sort {
        1 => b.node.size.cmp(&a.node.size).then(name),
        2 => b.node.mtime_ms.cmp(&a.node.mtime_ms).then(name),
        _ => name,
    }
}

fn name_cmp(a: &[u8], b: &[u8]) -> Ordering {
    utf16(a).cmp(utf16(b)).then_with(|| a.cmp(b))
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    let (opts, op_idx) = match scan(ctx, &args)? { Ok(v) => v, Err(poll) => return Ok(poll) };
    let budget = ctx.live_budget();
    let mut ops = KVec::new_in(budget);
    for &i in op_idx.as_slice() {
        let w = args.get(i).map_or(b"".as_slice(), KBytes::as_slice);
        ops.try_push(bytes_in(w, budget)?)?;
    }
    let given = ops.len();
    if given == 0 { ops.try_push(bytes_in(b".", budget)?)?; }
    let mut frame = Frame {
        opts, ops, given, phase: 0, idx: 0, in_flight: None,
        items: KVec::new_in(budget), diags: KVec::new_in(budget), out: KVec::new_in(budget),
        pos: 0, checked: false, fail2: false, emitted: false,
        files_idx: KVec::new_in(budget), dirs_idx: KVec::new_in(budget), all_idx: KVec::new_in(budget),
        build_idx: 0, cur_idx: 0, cur_path: KBytes::new_in(budget), listing: None,
        sub: 0, entries: KVec::new_in(budget), follow_idx: 0,
        now_ms: ctx.fiber.shell.virt_ms.get() as i64, clock_asked: false, clock_done: false,
        stack: KVec::new_in(budget), cur_display: KBytes::new_in(budget), cur_fs: KBytes::new_in(budget),
        cur_depth: 0, cur_headed: false, cur_stat: pseudo_stat(), trav_entries: 0, trav_work: 0,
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

#[derive(Eq, PartialEq)]
struct Name(KBytes);

impl Ord for Name {
    fn cmp(&self, other: &Self) -> Ordering {
        utf16(&self.0).cmp(utf16(&other.0)).then_with(|| self.0.cmp(&other.0))
    }
}

impl PartialOrd for Name {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

struct Entry {
    name: KBytes,
    node: Stat,
    followed: Option<Stat>,
    pseudo: bool,
}

fn pseudo_stat() -> Stat {
    Stat { kind: Kind::Dir, size: 0, mode: 0o755, mtime_ms: 0, dev: 0, ino: 0 }
}

struct Listing {
    names: KMap<(Name, usize), Stat>,
    in_flight: Option<VfsAccess>,
    scanned: bool,
    next_name: Option<(Name, usize)>,
    work: u64,
    all: u8,
    pseudo_done: bool,
    err: Option<Code>,
    collect: bool,
    collected: KVec<Entry>,
    scanned_count: u64,
}

impl Listing {
    fn new(ctx: &CmdCtx<'_>, all: u8) -> Self {
        Self {
            names: KMap::new_in(ctx.live_budget()), in_flight: None, scanned: false,
            next_name: None, work: 0, all, pseudo_done: false, err: None,
            collect: false, collected: KVec::new_in(ctx.live_budget()), scanned_count: 0,
        }
    }

    fn resume(&mut self, ctx: &mut CmdCtx<'_>, path: &[u8], mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if self.next_name.is_some() {
            return self.print(ctx);
        }
        if !self.scanned {
            if let Some(vfs) = self.in_flight.as_mut() {
                match vfs.poll(ctx, outcome)? {
                    VfsPoll::Pending(poll) => return Ok(poll),
                    VfsPoll::Ready(reply) => {
                        self.in_flight = None;
                        match reply {
                            Ok(VfsReply::EntriesPlus(mut list)) => {
                                let entries = limit_idx("maxTraversalEntries");
                                let work = limit_idx("maxTraversalWork");
                                self.scanned_count = list.len() as u64;
                                if list.len() as u64 > limit_val(ctx, entries) { return Err(traversal_limit(entries)); }
                                let passes = u64::from(list.len().max(1).ilog2()) + 1;
                                for i in 0..list.len() {
                                    let Some(slot) = list.as_mut_slice().get_mut(i) else { continue; };
                                    let st = slot.1;
                                    let name = core::mem::replace(&mut slot.0, KBytes::new_in(ctx.live_budget()));
                                    self.work = self.work.saturating_add(1).saturating_add((1 + name.len() as u64).saturating_mul(passes));
                                    if self.work > limit_val(ctx, work) { return Err(traversal_limit(work)); }
                                    ctx.charge_work(1 + (1 + name.len() as u64).saturating_mul(passes))?;
                                    self.names.try_insert((Name(name), 0), st)?;
                                }
                            }
                            Ok(_) => self.err = Some(Code::Io),
                            Err(code) => self.err = Some(code),
                        }
                        self.scanned = true;
                    }
                }
                return self.print(ctx);
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            io::charge_path(ctx, path.len())?;
            match VfsAccess::read_dir(ctx, path, true) { Ok(a) => self.in_flight = Some(a), Err(e) => return Err(e.into()) }
            return Ok(CmdPoll::Yield);
        }
        self.print(ctx)
    }

    fn print(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        if self.all == 2 && !self.pseudo_done {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            if self.collect {
                self.collected.try_push(Entry { name: bytes_in(b".", ctx.live_budget())?, node: pseudo_stat(), followed: None, pseudo: true })?;
                self.collected.try_push(Entry { name: bytes_in(b"..", ctx.live_budget())?, node: pseudo_stat(), followed: None, pseudo: true })?;
            } else {
                ctx.stdout(b".\n..\n")?;
            }
            self.pseudo_done = true;
        }
        let start = self.next_name.take();
        for ((name, index), stat) in self.names.iter_from(start.as_ref()) {
            if ctx.should_yield() {
                self.next_name = Some((Name(bytes_in(&name.0, ctx.live_budget())?), *index));
                return Ok(CmdPoll::Yield);
            }
            if self.all != 0 || !name.0.starts_with(b".") {
                if self.collect {
                    self.collected.try_push(Entry { name: bytes_in(&name.0, ctx.live_budget())?, node: *stat, followed: None, pseudo: false })?;
                } else {
                    ctx.stdout(&name.0)?;
                    ctx.stdout(b"\n")?;
                }
            }
        }
        Ok(CmdPoll::Done(0))
    }
}

fn utf16(name: &[u8]) -> core::str::EncodeUtf16<'_> {
    core::str::from_utf8(name).unwrap_or_default().encode_utf16()
}
