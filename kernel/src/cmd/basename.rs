use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
use crate::fiber::BYTE_CHUNK;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "basename", kind: CommandKind::Standard, flags: &["-a", "-s"], start }];

const HELP: &str = "\
basename - strip directory and suffix from filenames

Usage: basename NAME [SUFFIX]
  or:  basename OPTION... NAME...

Options:
  -a, --multiple       support multiple arguments and treat each as a NAME
  -s, --suffix=SUFFIX  remove a trailing SUFFIX; implies -a
      --help           display this help and exit
";

fn scan_options(ctx: &mut CmdCtx<'_>, args: &[KBytes]) -> Result<Result<(bool, bool, Option<(usize, usize)>, usize), CmdPoll>, Fail> {
    let (mut multiple, mut zero, mut suffix_loc, mut i) = (false, false, None, 0);
    while i < args.len() {
        let w = args[i].as_slice();
        if !w.starts_with(b"-") || w == b"-" { return Ok(Ok((multiple, zero, suffix_loc, i))); }
        if w == b"--" { return Ok(Ok((multiple, zero, suffix_loc, i + 1))); }
        if w.starts_with(b"--") {
            if w == b"--multiple" { multiple = true; }
            else if w == b"--zero" { zero = true; }
            else if w == b"--suffix" {
                if i + 1 >= args.len() {
                    return Ok(Err(support::usage_error(ctx, "basename", b"option '--suffix' requires an argument", 1)?));
                }
                i += 1;
                suffix_loc = Some((i, 0));
                multiple = true;
            } else if w.starts_with(b"--suffix=") {
                suffix_loc = Some((i, 9));
                multiple = true;
            } else {
                return Ok(Err(support::unknown_option(ctx, "basename", w)?));
            }
        } else {
            let mut p = 1;
            while p < w.len() {
                match w[p] {
                    b'a' => { multiple = true; p += 1; }
                    b'z' => { zero = true; p += 1; }
                    b's' => {
                        multiple = true;
                        if p + 1 < w.len() { suffix_loc = Some((i, p + 1)); }
                        else if i + 1 < args.len() { i += 1; suffix_loc = Some((i, 0)); }
                        else { return Ok(Err(support::usage_error(ctx, "basename", b"option requires an argument -- 's'", 1)?)); }
                        p = w.len();
                    }
                    _ => return Ok(Err(support::invalid_bundle_opt(ctx, "basename", &w[p..])?)),
                }
            }
        }
        i += 1;
    }
    Ok(Ok((multiple, zero, suffix_loc, args.len())))
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work(args.len() as u64 + 1)?;
    let (multiple, zero, mut suffix_loc, op_start) = match scan_options(ctx, &args)? {
        Ok(parsed) => parsed,
        Err(poll) => return Ok(poll),
    };
    let n_ops = args.len() - op_start;
    if n_ops == 0 { return support::usage_error(ctx, "basename", b"missing operand", 1); }
    let count = if multiple { n_ops } else if n_ops >= 3 {
        let extra = args[op_start + 2].as_slice();
        let mut msg = KBytes::with_capacity_in(16 + extra.len(), ctx.live_budget())?;
        msg.try_extend_from_slice(b"extra operand '")?;
        msg.try_extend_from_slice(extra)?;
        msg.try_push(b'\'')?;
        return support::usage_error(ctx, "basename", &msg, 1);
    } else {
        if n_ops == 2 { suffix_loc = Some((op_start + 1, 0)); }
        1
    };

    let suffix = suffix_loc.map_or(b"".as_slice(), |(si, so)| &args[si][so..]);
    let mut total: u64 = 0;
    for idx in op_start..op_start + count {
        let line_len = (compute_basename(&args[idx], suffix).len() as u64).checked_add(1).ok_or(Fail::Output)?;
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
        Some(pos) => &trimmed[pos + 1..],
        None => trimmed,
    };
    if !suffix.is_empty() && base.len() > suffix.len() && base.ends_with(suffix) {
        &base[..base.len() - suffix.len()]
    } else {
        base
    }
}

struct Basename { args: KVec<KBytes>, op_start: usize, count: usize, suffix_loc: Option<(usize, usize)>, delim: u8, idx: usize, pos: usize }

impl CmdFrame for Basename {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let suffix = self.suffix_loc.map_or(b"".as_slice(), |(si, so)| &self.args[si][so..]);
        let mut buf = [0u8; BYTE_CHUNK];
        while self.idx < self.count {
            let base = compute_basename(&self.args[self.op_start + self.idx], suffix);
            let line_len = base.len() + 1;
            while self.pos < line_len {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                let mut n = 0;
                if self.pos < base.len() {
                    let take = (base.len() - self.pos).min(BYTE_CHUNK);
                    buf[..take].copy_from_slice(&base[self.pos..self.pos + take]);
                    n += take;
                }
                if self.pos + n == base.len() && n < BYTE_CHUNK { buf[n] = self.delim; n += 1; }
                ctx.stdout(&buf[..n])?;
                self.pos += n;
            }
            self.idx += 1;
            self.pos = 0;
        }
        Ok(CmdPoll::Done(0))
    }
}
