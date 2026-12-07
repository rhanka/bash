use super::{
    dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes,
    KVec, Outcome,
};
use crate::fiber::BYTE_CHUNK;
use crate::util::Env;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "env",
    kind: CommandKind::Standard,
    flags: &["-i", "-u"],
    start,
}];

const HELP: &str = "env - run a program in a modified environment\n\nUsage: env [OPTION]... [NAME=VALUE]... [COMMAND [ARG]...]\n\nOptions:\n  -i, --ignore-environment  start with an empty environment\n  -u NAME, --unset=NAME     remove NAME from the environment\n      --help                display this help and exit\n";

fn wants_env_help(args: &[KBytes]) -> bool {
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if w == b"--help" { return true; }
        if w == b"-u" {
            i = i.saturating_add(1);
            if args.get(i).is_some_and(|a| a.as_slice() == b"--help") { return true; }
        } else if !w.starts_with(b"-") && !w.contains(&b'=') {
            return false;
        }
        i = i.saturating_add(1);
    }
    false
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if wants_env_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget();
    let mut ignore_env = false;
    let mut removals = KVec::<(usize, usize)>::new_in(budget);
    let mut assigns = KVec::<(usize, usize)>::new_in(budget);
    let mut has_command = false;
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if w == b"-i" || w == b"--ignore-environment" || w == b"-" { ignore_env = true; }
        else if w == b"-u" {
            if i.saturating_add(1) < args.len() { i = i.saturating_add(1); removals.try_push((i, 0))?; }
        } else if w.starts_with(b"-u") { removals.try_push((i, 2))?; }
        else if w.starts_with(b"--unset=") { removals.try_push((i, 8))?; }
        else if w.starts_with(b"--") { return support::unknown_option(ctx, "env", w); }
        else if w.starts_with(b"-") && w.len() > 1 {
            let mut has_i = false;
            for (p, &b) in w.iter().enumerate().skip(1) {
                match b {
                    b'i' => has_i = true,
                    b'u' => {}
                    _ => return support::invalid_bundle_opt(ctx, "env", w.get(p..).unwrap_or(b"")),
                }
            }
            ignore_env |= has_i;
        } else if let Some(eq) = w.iter().position(|&b| b == b'=') { assigns.try_push((i, eq))?; }
        else { has_command = true; break; }
        i = i.saturating_add(1);
    }
    if has_command {
        return support::usage_error(ctx, "env", b"command execution not supported in this context", 1);
    }

    let mut set = Env::new_in(ctx.live_budget());
    if !ignore_env {
        let env_units = (ctx.env().len() as u64).max(1);
        ctx.charge_work(env_units)?;
        for (name, entry) in ctx.env().iter() {
            if entry.exported { set.insert_shared(name, entry.clone())?; }
        }
        for &(ri, ro) in removals.iter() {
            if let Some(name) = args.get(ri).and_then(|a| a.get(ro..)) {
                if let Some(pos) = set.position(name) { set.remove_at(pos); }
            }
        }
    }
    for &(ai, eq) in assigns.iter() {
        if let Some(w) = args.get(ai) {
            if let (Some(k), Some(v)) = (w.get(..eq), w.get(eq.saturating_add(1)..)) {
                set.set(k, v, true)?;
            }
        }
    }

    let mut total: u64 = 0;
    for (name, entry) in set.iter() {
        let line_len = (name.bytes().len() as u64)
            .checked_add(2)
            .and_then(|n| n.checked_add(entry.value.len() as u64))
            .ok_or(Fail::Output)?;
        total = total.checked_add(line_len).ok_or(Fail::Output)?;
        ctx.charge_work(line_len.div_ceil(BYTE_CHUNK as u64).max(1))?;
    }
    if !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }

    let mut frame = EnvList { set, idx: 0, pos: 0 };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

struct EnvList { set: Env, idx: usize, pos: usize }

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

impl CmdFrame for EnvList {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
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
                copy_segment(&mut buf, &mut filled, b"\n", k.len().saturating_add(1).saturating_add(v.len()), self.pos);
                if filled == 0 { break; }
                if let Some(out) = buf.get(..filled) { ctx.stdout(out)?; }
                self.pos = self.pos.saturating_add(filled);
            }
            self.idx = self.idx.saturating_add(1);
            self.pos = 0;
        }
        Ok(CmdPoll::Done(0))
    }
}
