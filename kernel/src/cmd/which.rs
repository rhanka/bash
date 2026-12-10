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

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget().clone();
    let mut all = false;
    let mut silent = false;
    let mut opts_done = false;
    let mut progs: KVec<usize> = KVec::new_in(&budget);
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if opts_done {
            progs.try_push(i)?;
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
            progs.try_push(i)?;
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

    let mut frame = Which {
        args,
        progs,
        raw,
        poff: 0,
        pi: 0,
        slash_tried: false,
        cur: KBytes::new_in(&budget),
        access: None,
        out: KChunks::new_in(&budget),
        written: 0,
        matched: false,
        any_fail: false,
        total: 0,
        all,
        silent,
        flushing: false,
        status: 1,
    };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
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
