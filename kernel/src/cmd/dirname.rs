use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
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

    let mut frame = Dirname { args, op_start, delim: if zero { b'\0' } else { b'\n' }, idx: 0, pos: 0 };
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

struct Dirname { args: KVec<KBytes>, op_start: usize, delim: u8, idx: usize, pos: usize }

impl CmdFrame for Dirname {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let mut buf = [0u8; BYTE_CHUNK];
        while let Some(arg) = self.args.get(self.op_start.saturating_add(self.idx)) {
            let base = compute_dirname(arg);
            let line_len = base.len().saturating_add(1);
            while self.pos < line_len {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                let mut n = 0usize;
                if let Some(src) = base.get(self.pos..) {
                    for (d, s) in buf.iter_mut().zip(src.iter()) {
                        *d = *s;
                        n = n.saturating_add(1);
                    }
                }
                if self.pos.saturating_add(n) == base.len() {
                    if let Some(slot) = buf.get_mut(n) {
                        *slot = self.delim;
                        n = n.saturating_add(1);
                    }
                }
                if n == 0 { break; }
                if let Some(out) = buf.get(..n) { ctx.stdout(out)?; }
                self.pos = self.pos.saturating_add(n);
            }
            self.idx = self.idx.saturating_add(1);
            self.pos = 0;
        }
        Ok(CmdPoll::Done(0))
    }
}
