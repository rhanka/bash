use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome};
use crate::fiber::BYTE_CHUNK;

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

    let delim = if zero { b'\0' } else { b'\n' };
    let mut data = KChunks::new_in(&budget);
    let mut total: u64 = 0;
    let mut status: i32 = 0;
    let add = |data: &mut KChunks, total: &mut u64, parts: &[&[u8]]| -> Result<(), Fail> {
        for part in parts {
            *total = total.checked_add(part.len() as u64).ok_or(Fail::Output)?;
            data.try_append(part)?;
        }
        *total = total.checked_add(1).ok_or(Fail::Output)?;
        data.try_append(&[delim])?;
        Ok(())
    };
    if names.is_empty() {
        for (name, entry) in ctx.env().iter() {
            if entry.exported {
                add(&mut data, &mut total, &[name.bytes(), b"=", entry.value.as_slice()])?;
            }
        }
    } else {
        for &ni in names.iter() {
            let Some(name) = args.get(ni).map(KBytes::as_slice) else { continue; };
            match ctx.env().get(name) {
                Some(entry) if entry.exported => {
                    let v = entry.value.as_slice();
                    add(&mut data, &mut total, &[v])?;
                }
                _ => status = 1,
            }
        }
    }
    ctx.charge_work(total.div_ceil(BYTE_CHUNK as u64).max(1))?;
    if !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }

    let mut frame = Flush { data, written: 0, status };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

struct Flush { data: KChunks, written: u64, status: i32 }

impl CmdFrame for Flush {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        match support::flush_chunks(ctx, &self.data, &mut self.written)? {
            CmdPoll::Done(_) => Ok(CmdPoll::Done(self.status)),
            poll => Ok(poll),
        }
    }
}
