use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome};
use crate::fiber::BYTE_CHUNK;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "dirname", kind: CommandKind::Standard, flags: &[], start }];

const HELP: &str = "dirname - strip last component from file name\n\nUsage: dirname [OPTION] NAME...\n\nOptions:\n      --help       display this help and exit\n";

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let mut zero = false;
    let mut op_start = args.len();
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if w == b"--" { op_start = i.saturating_add(1); break; }
        if w.starts_with(b"--") {
            if w == b"--zero" { zero = true; }
            else { return support::unknown_option(ctx, "dirname", w); }
        } else if w.starts_with(b"-") && w.len() > 1 {
            let mut p = 1usize;
            let mut bad: Option<usize> = None;
            while let Some(&b) = w.get(p) {
                if b == b'z' { p = p.saturating_add(1); } else { bad = Some(p); break; }
            }
            if let Some(p) = bad {
                return support::invalid_bundle_opt(ctx, "dirname", w.get(p..).unwrap_or(b""));
            }
            zero = true;
        } else {
            op_start = i;
            break;
        }
        i = i.saturating_add(1);
    }
    if op_start >= args.len() { return support::usage_error(ctx, "dirname", b"missing operand", 1); }

    let budget = ctx.live_budget().clone();
    let delim = if zero { b'\0' } else { b'\n' };
    let mut data = KChunks::new_in(&budget);
    let mut total: u64 = 0;
    for arg in args.iter().skip(op_start) {
        let base = compute_dirname(arg);
        total = total
            .checked_add(base.len() as u64)
            .and_then(|n| n.checked_add(1))
            .ok_or(Fail::Output)?;
        data.try_append(base)?;
        data.try_append(&[delim])?;
    }
    ctx.charge_work(total.div_ceil(BYTE_CHUNK as u64).max(1))?;
    if !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }

    let mut frame = Flush { data, written: 0 };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

fn compute_dirname(name: &[u8]) -> &[u8] {
    let mut s = name;
    while let Some(rest) = s.strip_suffix(b"/") { s = rest; }
    if s.is_empty() {
        return if name.is_empty() { b"." } else { b"/" };
    }
    match s.iter().rposition(|&b| b == b'/') {
        None => b".",
        Some(0) => b"/",
        Some(pos) => s.get(..pos).unwrap_or(b"/"),
    }
}

struct Flush { data: KChunks, written: u64 }

impl CmdFrame for Flush {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        support::flush_chunks(ctx, &self.data, &mut self.written)
    }
}
