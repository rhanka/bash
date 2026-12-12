use super::{support, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KChunks, KVec};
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

    let mut buf = [0u8; BYTE_CHUNK];
    let mut written: u64 = 0;
    while written < data.len() {
        let n = data.read_at(written, &mut buf);
        if n == 0 { break; }
        if let Some(chunk) = buf.get(..n) { ctx.stdout(chunk)?; }
        written = written.saturating_add(n as u64);
    }
    Ok(CmdPoll::Done(status))
}
