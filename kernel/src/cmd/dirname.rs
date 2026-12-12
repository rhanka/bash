use super::{support, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};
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

    let mut total: u64 = 0;
    for arg in args.iter().skip(op_start) {
        let line_len = (compute_dirname(arg).len() as u64).checked_add(1).ok_or(Fail::Output)?;
        total = total.checked_add(line_len).ok_or(Fail::Output)?;
    }
    ctx.charge_work(total.div_ceil(BYTE_CHUNK as u64).max(1))?;
    if !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }

    let delim = if zero { b'\0' } else { b'\n' };
    for arg in args.iter().skip(op_start) {
        for chunk in compute_dirname(arg).chunks(BYTE_CHUNK) {
            ctx.stdout(chunk)?;
        }
        ctx.stdout(&[delim])?;
    }
    Ok(CmdPoll::Done(0))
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
