use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
use crate::fiber::BYTE_CHUNK;
use crate::util::Env;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "printenv", kind: CommandKind::Standard, flags: &[], start }];

const HELP: &str = "printenv - print all or part of environment\n\nUsage: printenv [OPTION]... [VARIABLE]...\n\nOptions:\n      --help       display this help and exit\n";

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget().clone();
    let mut zero = false;
    let mut opts_done = false;
    let mut names: KVec<usize> = KVec::new_in(&budget);
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if opts_done {
            names.try_push(i)?;
        } else if w == b"--" {
            opts_done = true;
        } else if w == b"--null" {
            zero = true;
        } else if w.starts_with(b"--") {
            return support::unknown_option(ctx, "printenv", w);
        } else if w.starts_with(b"-") && w.len() > 1 {
            let mut p = 1usize;
            let mut bad: Option<usize> = None;
            while let Some(&b) = w.get(p) {
                if b == b'0' { p = p.saturating_add(1); } else { bad = Some(p); break; }
            }
            if let Some(p) = bad {
                return support::invalid_bundle_opt(ctx, "printenv", w.get(p..).unwrap_or(b""));
            }
            zero = true;
        } else {
            names.try_push(i)?;
        }
        i = i.saturating_add(1);
    }

    let listed = names.is_empty();
    let mut set = Env::new_in(ctx.live_budget());
    let mut total: u64 = 0;
    let mut status: i32 = 0;
    if listed {
        for (name, entry) in ctx.env().iter() {
            if entry.exported {
                set.insert_shared(name, entry.clone())?;
                let line_len = (name.bytes().len() as u64)
                    .checked_add(2)
                    .and_then(|n| n.checked_add(entry.value.len() as u64))
                    .ok_or(Fail::Output)?;
                total = total.checked_add(line_len).ok_or(Fail::Output)?;
            }
        }
    } else {
        for &ni in names.iter() {
            let Some(name) = args.get(ni).map(KBytes::as_slice) else { continue; };
            match ctx.env().get(name) {
                Some(entry) if entry.exported => {
                    let line_len = (entry.value.len() as u64).checked_add(1).ok_or(Fail::Output)?;
                    total = total.checked_add(line_len).ok_or(Fail::Output)?;
                }
                _ => status = 1,
            }
        }
    }
    ctx.charge_work(total.div_ceil(BYTE_CHUNK as u64).max(1))?;
    if !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }

    let mut frame = Printenv {
        args,
        set,
        names,
        listed,
        delim: if zero { b'\0' } else { b'\n' },
        idx: 0,
        pos: 0,
        status,
    };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

fn copy_segment(dst: &mut [u8], filled: &mut usize, seg: &[u8], seg_start: usize, pos: usize) {
    let cur = pos.saturating_add(*filled);
    let Some(off) = cur.checked_sub(seg_start) else { return; };
    let Some(src) = seg.get(off..) else { return; };
    let Some(out) = dst.get_mut(*filled..) else { return; };
    let mut take = 0usize;
    for (d, s) in out.iter_mut().zip(src.iter()) {
        *d = *s;
        take = take.saturating_add(1);
    }
    *filled = filled.saturating_add(take);
}

struct Printenv {
    args: KVec<KBytes>,
    set: Env,
    names: KVec<usize>,
    listed: bool,
    delim: u8,
    idx: usize,
    pos: usize,
    status: i32,
}

impl Printenv {
    fn resume_listed(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        let delim = [self.delim];
        let mut buf = [0u8; BYTE_CHUNK];
        while let Some((name, entry)) = self.set.entry(self.idx) {
            let (k, v) = (name.bytes(), entry.value.as_slice());
            let line_len = k.len().saturating_add(2).saturating_add(v.len());
            while self.pos < line_len {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                let mut filled = 0;
                copy_segment(&mut buf, &mut filled, k, 0, self.pos);
                copy_segment(&mut buf, &mut filled, b"=", k.len(), self.pos);
                copy_segment(&mut buf, &mut filled, v, k.len().saturating_add(1), self.pos);
                copy_segment(&mut buf, &mut filled, &delim, k.len().saturating_add(1).saturating_add(v.len()), self.pos);
                if filled == 0 { break; }
                if let Some(out) = buf.get(..filled) { ctx.stdout(out)?; }
                self.pos = self.pos.saturating_add(filled);
            }
            self.idx = self.idx.saturating_add(1);
            self.pos = 0;
        }
        Ok(CmdPoll::Done(self.status))
    }

    fn resume_named(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        let delim = [self.delim];
        let mut buf = [0u8; BYTE_CHUNK];
        while let Some(&ni) = self.names.get(self.idx) {
            let mut filled = 0usize;
            let mut line_len = 0usize;
            let mut found = false;
            {
                let name = self.args.get(ni).map(KBytes::as_slice).unwrap_or(b"");
                if let Some(entry) = ctx.env().get(name) {
                    if entry.exported {
                        found = true;
                        let v = entry.value.as_slice();
                        line_len = v.len().saturating_add(1);
                        copy_segment(&mut buf, &mut filled, v, 0, self.pos);
                        copy_segment(&mut buf, &mut filled, &delim, v.len(), self.pos);
                    }
                }
            }
            if !found {
                self.idx = self.idx.saturating_add(1);
                self.pos = 0;
                continue;
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            if filled == 0 { break; }
            if let Some(out) = buf.get(..filled) { ctx.stdout(out)?; }
            self.pos = self.pos.saturating_add(filled);
            if self.pos >= line_len {
                self.idx = self.idx.saturating_add(1);
                self.pos = 0;
            }
        }
        Ok(CmdPoll::Done(self.status))
    }
}

impl CmdFrame for Printenv {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if self.listed { self.resume_listed(ctx) } else { self.resume_named(ctx) }
    }
}
