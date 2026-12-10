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
const H_RAW: usize = 72;
const H_PDATA: usize = 80;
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
    let mut off = H_PDATA;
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
    let mut data = KBytes::new_in(&budget);
    data.try_extend_from_slice(&[0u8; H_PDATA])?;
    let mut count = 0u64;
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        let is_prog = if opts_done {
            true
        } else if w == b"--" {
            opts_done = true;
            false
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
            false
        } else {
            true
        };
        if is_prog {
            count = count.saturating_add(1);
            data.try_extend_from_slice(&(w.len() as u64).to_le_bytes())?;
            data.try_extend_from_slice(w)?;
        }
        i = i.saturating_add(1);
    }
    set_word(data.as_mut_slice(), H_PROGS, count);
    let raw_off = data.len() as u64;
    set_word(data.as_mut_slice(), H_RAW, raw_off);
    let raw: &[u8] = match ctx.env().get(b"PATH") {
        Some(entry) if !entry.value.as_slice().is_empty() => entry.value.as_slice(),
        _ => b"/usr/bin:/bin",
    };
    data.try_extend_from_slice(raw)?;

    let mut frame = VfsAccess::stat(ctx, b"/", true)?;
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
                            let raw_off = word(self.data.as_slice(), H_RAW) as usize;
                            let seg = self
                                .data
                                .as_slice()
                                .get(raw_off.saturating_add(w[2] as usize)..raw_off.saturating_add(w[3] as usize))
                                .unwrap_or(b"");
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
            let raw_off = word(self.data.as_slice(), H_RAW) as usize;
            let raw = self.data.as_slice().get(raw_off..).unwrap_or(b"");
            let seg = next_elem(raw, &mut poff);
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
            cand.try_extend_from_slice(raw.get(seg0..seg1).unwrap_or(b""))?;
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
