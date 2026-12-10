use super::{
    dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes,
    KChunks, KVec, Outcome, VfsAccess, VfsPoll, VfsReply,
};
use crate::fs::{Code, Kind};
use crate::mem::MemError;
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "which",
    kind: CommandKind::Standard,
    flags: &["-a", "-s"],
    start,
}];

const HELP: &str = "which - locate a command\n\nUsage: which [-as] program ...\n\nOptions:\n  -a         List all instances of executables found\n  -s         No output, just return 0 if found, 1 if not\n  --help     display this help and exit\n";

// The frame is the in-flight VfsAccess itself: a dedicated frame type would add one
// drop_in_place instantiation over the r10 ceiling. A Stat poll touches only req, a
// and wait, so b holds the raw PATH, data packs the scalars and program words, and
// out buffers the matches (rule 5). Header slots are u64 little-endian words.
const H_POFF: usize = 0;
const H_PI: usize = 8;
const H_SEG0: usize = 16;
const H_SEG1: usize = 24;
const H_TOTAL: usize = 32;
const H_WRITTEN: usize = 40;
const H_FLAGS: usize = 48;
const H_STATUS: usize = 56;
const H_PROGS: usize = 64;
const F_MATCHED: u64 = 1;
const F_ANY_FAIL: u64 = 2;
const F_SLASH: u64 = 4;
const F_ALL: u64 = 8;
const F_SILENT: u64 = 16;
const F_FLUSH: u64 = 32;
const F_ACCESS: u64 = 64;

fn word(data: &[u8], off: usize) -> u64 {
    let mut buf = [0u8; 8];
    if let Some(s) = data.get(off..off.saturating_add(8)) {
        buf.copy_from_slice(s);
    }
    u64::from_le_bytes(buf)
}

fn set_word(data: &mut [u8], off: usize, val: u64) {
    if let Some(s) = data.get_mut(off..off.saturating_add(8)) {
        s.copy_from_slice(&val.to_le_bytes());
    }
}

fn prog_count(data: &[u8]) -> usize {
    word(data, H_PROGS) as usize
}

fn prog_at(data: &[u8], idx: usize) -> Option<&[u8]> {
    let mut off = H_PROGS.saturating_add(8);
    let mut i = 0usize;
    while i < prog_count(data) {
        let len = word(data, off) as usize;
        off = off.saturating_add(8);
        let end = off.saturating_add(len);
        if i == idx {
            return data.get(off..end);
        }
        off = end;
        i = i.saturating_add(1);
    }
    None
}

fn save(acc: &mut VfsAccess, words: &[u64; 6], flags: u64, status: i32) {
    let d = acc.data.as_mut_slice();
    set_word(d, H_POFF, words[0]);
    set_word(d, H_PI, words[1]);
    set_word(d, H_SEG0, words[2]);
    set_word(d, H_SEG1, words[3]);
    set_word(d, H_TOTAL, words[4]);
    set_word(d, H_WRITTEN, words[5]);
    set_word(d, H_FLAGS, flags);
    set_word(d, H_STATUS, status as u64);
}

fn next_elem(raw: &[u8], poff: &mut usize) -> Option<(usize, usize)> {
    while *poff <= raw.len() {
        let start = *poff;
        let mut end = start;
        while end < raw.len() && raw.get(end) != Some(&b':') {
            end = end.saturating_add(1);
        }
        *poff = end.saturating_add(1);
        if end > start {
            return Some((start, end));
        }
        if end >= raw.len() {
            return None;
        }
    }
    None
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget().clone();
    let mut all = false;
    let mut silent = false;
    let mut opts_done = false;
    let mut progs: KVec<KBytes> = KVec::new_in(&budget);
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if opts_done {
            progs.try_push(bytes_in(w, &budget)?)?;
        } else if w == b"--" {
            opts_done = true;
        } else if w.starts_with(b"--") {
            return support::unknown_option(ctx, "which", w);
        } else if w.starts_with(b"-") && w.len() > 1 {
            let mut p = 1usize;
            while let Some(&b) = w.get(p) {
                match b {
                    b'a' => all = true,
                    b's' => silent = true,
                    _ => return support::invalid_bundle_opt(ctx, "which", w.get(p..).unwrap_or(b"")),
                }
                p = p.saturating_add(1);
            }
        } else {
            progs.try_push(bytes_in(w, &budget)?)?;
        }
        i = i.saturating_add(1);
    }

    let mut raw: Option<KBytes> = None;
    if let Some(entry) = ctx.env().get(b"PATH") {
        if !entry.value.as_slice().is_empty() {
            raw = Some(bytes_in(entry.value.as_slice(), &budget)?);
        }
    }
    let raw = match raw {
        Some(r) => r,
        None => bytes_in(b"/usr/bin:/bin", &budget)?,
    };

    let mut data = KBytes::new_in(&budget);
    data.try_extend_from_slice(&[0u8; H_PROGS])?;
    data.try_extend_from_slice(&(progs.len() as u64).to_le_bytes())?;
    for prog in progs.iter() {
        data.try_extend_from_slice(&(prog.len() as u64).to_le_bytes())?;
        data.try_extend_from_slice(prog.as_slice())?;
    }
    let mut frame = VfsAccess::stat(ctx, b"/", true)?;
    frame.b = raw;
    frame.data = data;
    frame.out = KChunks::new_in(&budget);
    let flags = (all as u64) * F_ALL + (silent as u64) * F_SILENT;
    save(&mut frame, &[0; 6], flags, 1);
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}
impl CmdFrame for VfsAccess {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            let d = self.data.as_slice();
            let mut w = [0u64; 6];
            w[0] = word(d, H_POFF);
            w[1] = word(d, H_PI);
            w[2] = word(d, H_SEG0);
            w[3] = word(d, H_SEG1);
            w[4] = word(d, H_TOTAL);
            w[5] = word(d, H_WRITTEN);
            let mut flags = word(d, H_FLAGS);
            let status = word(d, H_STATUS) as i32;
            let all = flags & F_ALL != 0;
            let silent = flags & F_SILENT != 0;
            if flags & F_FLUSH != 0 {
                let mut written = w[5];
                let poll = support::flush_chunks(ctx, &self.out, &mut written)?;
                w[5] = written;
                save(self, &w, flags, status);
                return Ok(match poll {
                    CmdPoll::Done(_) => CmdPoll::Done(status),
                    other => other,
                });
            }
            if flags & F_ACCESS != 0 {
                let reply = match self.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(poll),
                    VfsPoll::Ready(reply) => reply,
                };
                flags &= !F_ACCESS;
                match reply {
                    Err(Code::NoSpace) => return Err(Fail::Mem(MemError::Ceiling)),
                    Ok(VfsReply::Info(st)) if st.kind == Kind::File => {
                        flags |= F_MATCHED;
                        if !silent {
                            let prog = prog_at(self.data.as_slice(), w[1] as usize).unwrap_or(b"");
                            let slashed = prog.contains(&b'/');
                            let raw = self.b.as_slice();
                            let seg = raw.get(w[2] as usize..w[3] as usize).unwrap_or(b"");
                            let extra = (if slashed { prog.len() } else { seg.len().saturating_add(1).saturating_add(prog.len()) } as u64)
                                .checked_add(1)
                                .ok_or(Fail::Output)?;
                            w[4] = w[4].checked_add(extra).ok_or(Fail::Output)?;
                            if !slashed {
                                self.out.try_append(seg)?;
                                self.out.try_append(b"/")?;
                            }
                            self.out.try_append(prog)?;
                            self.out.try_append(b"\n")?;
                        }
                    }
                    _ => {}
                }
                save(self, &w, flags, status);
                continue;
            }
            let count = prog_count(self.data.as_slice());
            if w[1] as usize >= count {
                let status_now = if flags & F_ANY_FAIL != 0 || count == 0 { 1 } else { 0 };
                if silent {
                    return Ok(CmdPoll::Done(status_now));
                }
                if !ctx.fiber.out_len_ok(w[4]) { return Err(Fail::Output); }
                flags |= F_FLUSH;
                save(self, &w, flags, status_now);
                continue;
            }
            if ctx.should_yield() {
                save(self, &w, flags, status);
                return Ok(CmdPoll::Yield);
            }
            let prog_bytes = match prog_at(self.data.as_slice(), w[1] as usize) {
                Some(p) => bytes_in(p, ctx.live_budget())?,
                None => {
                    if flags & F_MATCHED == 0 { flags |= F_ANY_FAIL; }
                    flags &= !(F_MATCHED | F_SLASH);
                    w[0] = 0;
                    w[1] = w[1].saturating_add(1);
                    save(self, &w, flags, status);
                    continue;
                }
            };
            let finish = |w: &mut [u64; 6], flags: &mut u64| {
                if *flags & F_MATCHED == 0 { *flags |= F_ANY_FAIL; }
                *flags &= !(F_MATCHED | F_SLASH);
                w[0] = 0;
                w[1] = w[1].saturating_add(1);
            };
            if prog_bytes.as_slice().contains(&b'/') {
                if flags & F_SLASH != 0 {
                    finish(&mut w, &mut flags);
                    save(self, &w, flags, status);
                    continue;
                }
                flags |= F_SLASH;
                if prog_bytes.as_slice().contains(&0) {
                    save(self, &w, flags, status);
                    continue;
                }
                ctx.charge_work(1)?;
                let budget = ctx.live_budget().clone();
                let mut next = VfsAccess::stat(ctx, prog_bytes.as_slice(), true)?;
                next.b = core::mem::replace(&mut self.b, KBytes::new_in(&budget));
                next.data = core::mem::replace(&mut self.data, KBytes::new_in(&budget));
                next.out = core::mem::replace(&mut self.out, KChunks::new_in(&budget));
                *self = next;
                save(self, &w, flags | F_ACCESS, status);
                continue;
            }
            if !all && flags & F_MATCHED != 0 {
                finish(&mut w, &mut flags);
                save(self, &w, flags, status);
                continue;
            }
            let mut poff = w[0] as usize;
            let seg = next_elem(self.b.as_slice(), &mut poff);
            w[0] = poff as u64;
            let Some((seg0, seg1)) = seg else {
                finish(&mut w, &mut flags);
                save(self, &w, flags, status);
                continue;
            };
            w[2] = seg0 as u64;
            w[3] = seg1 as u64;
            let budget = ctx.live_budget().clone();
            let mut cand = KBytes::new_in(&budget);
            cand.try_extend_from_slice(self.b.as_slice().get(seg0..seg1).unwrap_or(b""))?;
            cand.try_push(b'/')?;
            cand.try_extend_from_slice(prog_bytes.as_slice())?;
            if cand.contains(&0) {
                save(self, &w, flags, status);
                continue;
            }
            ctx.charge_work(1)?;
            let mut next = VfsAccess::stat(ctx, cand.as_slice(), true)?;
            next.b = core::mem::replace(&mut self.b, KBytes::new_in(&budget));
            next.data = core::mem::replace(&mut self.data, KBytes::new_in(&budget));
            next.out = core::mem::replace(&mut self.out, KChunks::new_in(&budget));
            *self = next;
            save(self, &w, flags | F_ACCESS, status);
        }
    }
}

struct Which {
    args: KVec<KBytes>,
    progs: KVec<usize>,
    raw: KBytes,
    poff: usize,
    pi: usize,
    slash_tried: bool,
    cur: KBytes,
    access: Option<VfsAccess>,
    out: KChunks,
    written: u64,
    matched: bool,
    any_fail: bool,
    total: u64,
    all: bool,
    silent: bool,
    flushing: bool,
    status: i32,
}

impl Which {
    fn finish_program(&mut self) {
        if !self.matched { self.any_fail = true; }
        self.matched = false;
        self.slash_tried = false;
        self.poff = 0;
        self.pi = self.pi.saturating_add(1);
    }

    fn next_elem(&mut self) -> Option<(usize, usize)> {
        while self.poff <= self.raw.len() {
            let start = self.poff;
            let mut end = start;
            while end < self.raw.len() && self.raw.get(end) != Some(&b':') {
                end = end.saturating_add(1);
            }
            self.poff = end.saturating_add(1);
            if end > start {
                return Some((start, end));
            }
            if end >= self.raw.len() {
                return None;
            }
        }
        None
    }
}

impl CmdFrame for Which {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if self.flushing {
                return match support::flush_chunks(ctx, &self.out, &mut self.written)? {
                    CmdPoll::Done(_) => Ok(CmdPoll::Done(self.status)),
                    poll => Ok(poll),
                };
            }
            if let Some(mut acc) = self.access.take() {
                let reply = match acc.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => {
                        self.access = Some(acc);
                        return Ok(poll);
                    }
                    VfsPoll::Ready(reply) => reply,
                };
                match reply {
                    Err(Code::NoSpace) => return Err(Fail::Mem(MemError::Ceiling)),
                    Ok(VfsReply::Info(st)) if st.kind == Kind::File => {
                        self.matched = true;
                        if !self.silent {
                            let extra = (self.cur.len() as u64).checked_add(1).ok_or(Fail::Output)?;
                            self.total = self.total.checked_add(extra).ok_or(Fail::Output)?;
                            self.out.try_append(&self.cur)?;
                            self.out.try_append(b"\n")?;
                        }
                    }
                    _ => {}
                }
                continue;
            }
            let Some(&prog_ix) = self.progs.get(self.pi) else {
                self.status = if self.any_fail || self.progs.is_empty() { 1 } else { 0 };
                if self.silent { return Ok(CmdPoll::Done(self.status)); }
                if !ctx.fiber.out_len_ok(self.total) { return Err(Fail::Output); }
                self.flushing = true;
                continue;
            };
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            let has_slash = self.args.get(prog_ix).is_some_and(|p| p.as_slice().contains(&b'/'));
            if has_slash {
                if self.slash_tried {
                    self.finish_program();
                    continue;
                }
                self.slash_tried = true;
                let budget = ctx.live_budget().clone();
                match self.args.get(prog_ix) {
                    Some(p) if p.as_slice().contains(&0) => continue,
                    Some(p) => self.cur = bytes_in(p.as_slice(), &budget)?,
                    None => {
                        self.finish_program();
                        continue;
                    }
                }
                ctx.charge_work(1)?;
                self.access = Some(VfsAccess::stat(ctx, &self.cur, true)?);
            } else {
                if !self.all && self.matched {
                    self.finish_program();
                    continue;
                }
                let Some((seg, seg_end)) = self.next_elem() else {
                    self.finish_program();
                    continue;
                };
                let budget = ctx.live_budget().clone();
                let mut cand = KBytes::new_in(&budget);
                cand.try_extend_from_slice(self.raw.get(seg..seg_end).unwrap_or(b""))?;
                cand.try_push(b'/')?;
                match self.args.get(prog_ix) {
                    Some(p) => cand.try_extend_from_slice(p.as_slice())?,
                    None => {
                        self.finish_program();
                        continue;
                    }
                }
                self.cur = cand;
                if self.cur.contains(&0) { continue; }
                ctx.charge_work(1)?;
                self.access = Some(VfsAccess::stat(ctx, &self.cur, true)?);
            }
        }
    }
}
