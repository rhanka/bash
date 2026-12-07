use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
use crate::fiber::BYTE_CHUNK;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "basename", kind: CommandKind::Standard, flags: &["-a", "-s"], start }];

const HELP: &str = "basename - strip directory and suffix from filenames\n\nUsage: basename NAME [SUFFIX]\nbasename OPTION... NAME...\n\nOptions:\n  -a, --multiple   support multiple arguments\n  -s, --suffix=SUFFIX  remove a trailing SUFFIX\n      --help       display this help and exit\n";

fn scan_options(ctx: &mut CmdCtx<'_>, args: &[KBytes]) -> Result<Result<(bool, bool, Option<(usize, usize)>, usize), CmdPoll>, Fail> {
    let (mut multiple, mut zero, mut suffix_loc, mut i) = (false, false, None, 0usize);
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if !w.starts_with(b"-") || w == b"-" { return Ok(Ok((multiple, zero, suffix_loc, i))); }
        if w == b"--" { return Ok(Ok((multiple, zero, suffix_loc, i.saturating_add(1)))); }
        if w.starts_with(b"--") {
            if w == b"--multiple" { multiple = true; }
            else if w == b"--zero" { zero = true; }
            else if w == b"--suffix" {
                if i.saturating_add(1) >= args.len() {
                    return Ok(Err(support::usage_error(ctx, "basename", b"option '--suffix' requires an argument", 1)?));
                }
                i = i.saturating_add(1);
                suffix_loc = Some((i, 0));
                multiple = true;
            } else if w.starts_with(b"--suffix=") {
                suffix_loc = Some((i, 9));
                multiple = true;
            } else {
                return Ok(Err(support::unknown_option(ctx, "basename", w)?));
            }
        } else {
            let mut p = 1usize;
            while let Some(&b) = w.get(p) {
                match b {
                    b'a' => { multiple = true; p = p.saturating_add(1); }
                    b'z' => { zero = true; p = p.saturating_add(1); }
                    b's' => {
                        multiple = true;
                        let next = p.saturating_add(1);
                        if next < w.len() { suffix_loc = Some((i, next)); }
                        else if i.saturating_add(1) < args.len() { i = i.saturating_add(1); suffix_loc = Some((i, 0)); }
                        else { return Ok(Err(support::usage_error(ctx, "basename", b"option requires an argument -- 's'", 1)?)); }
                        break;
                    }
                    _ => return Ok(Err(support::invalid_bundle_opt(ctx, "basename", w.get(p..).unwrap_or(b""))?)),
                }
            }
        }
        i = i.saturating_add(1);
    }
    Ok(Ok((multiple, zero, suffix_loc, args.len())))
}

fn slice_loc(args: &[KBytes], loc: Option<(usize, usize)>) -> &[u8] {
    loc.and_then(|(si, so)| args.get(si).and_then(|a| a.get(so..))).unwrap_or(b"")
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (multiple, zero, mut suffix_loc, op_start) = match scan_options(ctx, &args)? {
        Ok(parsed) => parsed,
        Err(poll) => return Ok(poll),
    };
    let n_ops = args.len().saturating_sub(op_start);
    if n_ops == 0 { return support::usage_error(ctx, "basename", b"missing operand", 1); }
    let count = if multiple { n_ops } else if n_ops >= 3 {
        let extra = args.get(op_start.saturating_add(2)).map_or(b"".as_slice(), KBytes::as_slice);
        let mut msg = KBytes::with_capacity_in(extra.len().saturating_add(16), ctx.live_budget())?;
        msg.try_extend_from_slice(b"extra operand '")?;
        msg.try_extend_from_slice(extra)?;
        msg.try_push(b'\'')?;
        return support::usage_error(ctx, "basename", &msg, 1);
    } else {
        if n_ops == 2 { suffix_loc = Some((op_start.saturating_add(1), 0)); }
        1
    };

    let suffix = slice_loc(&args, suffix_loc);
    let mut total: u64 = 0;
    for arg in args.iter().skip(op_start).take(count) {
        let line_len = (compute_basename(arg, suffix).len() as u64).checked_add(1).ok_or(Fail::Output)?;
        total = total.checked_add(line_len).ok_or(Fail::Output)?;
        ctx.charge_work(line_len.div_ceil(BYTE_CHUNK as u64).max(1))?;
    }
    if !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }

    let mut frame = Basename { args, op_start, count, suffix_loc, delim: if zero { b'\0' } else { b'\n' }, idx: 0, pos: 0 };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

pub(crate) fn compute_basename<'a>(name: &'a [u8], suffix: &[u8]) -> &'a [u8] {
    if name.is_empty() { return b""; }
    let mut trimmed = name;
    while let Some(rest) = trimmed.strip_suffix(b"/") { trimmed = rest; }
    if trimmed.is_empty() { return b"/"; }
    let base = match trimmed.iter().rposition(|&b| b == b'/') {
        Some(pos) => trimmed.get(pos.saturating_add(1)..).unwrap_or(trimmed),
        None => trimmed,
    };
    if !suffix.is_empty() && base.len() > suffix.len() {
        base.strip_suffix(suffix).unwrap_or(base)
    } else {
        base
    }
}

struct Basename { args: KVec<KBytes>, op_start: usize, count: usize, suffix_loc: Option<(usize, usize)>, delim: u8, idx: usize, pos: usize }

impl CmdFrame for Basename {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let suffix = slice_loc(&self.args, self.suffix_loc);
        let mut buf = [0u8; BYTE_CHUNK];
        while self.idx < self.count {
            let Some(arg) = self.args.get(self.op_start.saturating_add(self.idx)) else { break; };
            let base = compute_basename(arg, suffix);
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
