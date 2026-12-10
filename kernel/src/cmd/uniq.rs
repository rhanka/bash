use super::support::{self, lines::{ix_at, ix_count, line_bytes, line_frame, LineFrame, K_UNIQ}, Dash, Inputs};
use super::{dyn_frame, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome, VfsAccess, VfsPoll};
use crate::fiber::BYTE_CHUNK;
use crate::fs::Code;
use crate::mem::{MemError, TryClone};
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "uniq", kind: CommandKind::Standard, flags: &["-c", "-d", "-u", "-i"], start }];

const HELP: &str = "uniq - report or omit repeated lines\n\nUsage: uniq [OPTION]... [INPUT [OUTPUT]]\n\nOptions:\n  -c, --count        prefix lines by the number of occurrences\n  -d, --repeated     only print duplicate lines\n  -i, --ignore-case  ignore case when comparing\n  -u, --unique       only print unique lines\n      --help         display this help and exit\n";

fn reason(code: Code) -> &'static str {
    match code {
        Code::NotFound => "No such file or directory", Code::Exists => "File exists",
        Code::NotDirectory => "Not a directory", Code::IsDirectory => "Is a directory",
        Code::NotEmpty => "Directory not empty", Code::Permission => "Permission denied",
        Code::Invalid => "Invalid argument", Code::TooLarge => "File too large",
        Code::Busy => "Device or resource busy", Code::CrossDevice => "Invalid cross-device link",
        Code::ReadOnly => "Read-only file system", Code::LinkLoop => "Too many levels of symbolic links",
        _ => "Input/output error",
    }
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (mut count, mut repeated, mut unique, mut fold) = (false, false, false, false);
    let mut operands = KVec::new_in(ctx.live_budget());
    let mut after_dd = false;
    for arg in args.iter() {
        let w = arg.as_slice();
        if after_dd || w == b"-" || !w.starts_with(b"-") { operands.try_push(arg.try_clone()?)?; continue; }
        if w == b"--" { after_dd = true; continue; }
        if w.starts_with(b"--") {
            match w {
                b"--count" => count = true, b"--repeated" => repeated = true,
                b"--unique" => unique = true, b"--ignore-case" => fold = true,
                _ => return support::unknown_option(ctx, "uniq", w),
            }
            continue;
        }
        for (p, &b) in w.iter().enumerate().skip(1) {
            match b {
                b'c' => count = true, b'd' => repeated = true,
                b'u' => unique = true, b'i' => fold = true,
                _ => return support::invalid_bundle_opt(ctx, "uniq", w.get(p..).unwrap_or(b"")),
            }
        }
    }
    if operands.len() > 2 {
        let third = operands.get(2).map_or(b"".as_slice(), KBytes::as_slice);
        let mut msg = KBytes::with_capacity_in(third.len().saturating_add(18), ctx.live_budget())?;
        msg.try_extend_from_slice(b"extra operand '")?;
        msg.try_extend_from_slice(third)?;
        msg.try_push(b'\'')?;
        return support::usage_error(ctx, "uniq", &msg, 1);
    }
    let mut in_ops = KVec::new_in(ctx.live_budget());
    if let Some(first) = operands.first() { in_ops.try_push(first.try_clone()?)?; }
    let output = operands.get(1).and_then(|o| if o.as_slice() == b"-" { None } else { Some(o.try_clone().ok()) }).unwrap_or(None);
    let inputs = Inputs::new(ctx, "uniq", in_ops, Dash::Stdin)?;
    let mut frame = line_frame(K_UNIQ, inputs, ctx.live_budget());
    frame.count = count;
    frame.repeated = repeated;
    frame.unique = unique;
    frame.fold = fold;
    frame.output = output;
    let poll = <LineFrame as super::CmdFrame>::resume(&mut frame, ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

fn emit_run(out: &mut KChunks, first: &[u8], len: u64, count: bool, repeated: bool, unique: bool) -> Result<(), Fail> {
    if len == 0 { return Ok(()); }
    let selected = if repeated { len >= 2 } else if unique { len == 1 } else { true };
    if selected {
        if count {
            let mut num = [0u8; 20];
            let digits = support::fmt_u64(len, &mut num);
            for _ in digits.len()..4 { out.try_append(b" ")?; }
            out.try_append(digits)?;
            out.try_append(b" ")?;
        }
        out.try_append(first)?;
        out.try_append(b"\n")?;
    }
    Ok(())
}

fn lowered_eq(a: &str, b: &str) -> bool {
    let (mut ia, mut ib) = (a.chars(), b.chars());
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return true,
            (Some(ca), Some(cb)) => {
                let (mut la, mut lb) = (ca.to_lowercase(), cb.to_lowercase());
                loop {
                    match (la.next(), lb.next()) {
                        (None, None) => break,
                        (Some(x), Some(y)) if x == y => {}
                        _ => return false,
                    }
                }
            }
            _ => return false,
        }
    }
}

fn same_line(fold: bool, a: &[u8], b: &[u8]) -> bool {
    if a == b { return true; }
    if !fold { return false; }
    match (core::str::from_utf8(a), core::str::from_utf8(b)) {
        (Ok(sa), Ok(sb)) => lowered_eq(sa, sb),
        _ => a.len() == b.len() && a.iter().zip(b.iter()).all(|(&x, &y)| x.eq_ignore_ascii_case(&y)),
    }
}

#[inline(never)]
pub(crate) fn resume(f: &mut LineFrame, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if f.phase == 0 {
            if let Some(poll) = f.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            f.phase = 1;
        }
        if f.phase == 1 {
            if f.ensure_lines(ctx, 0)? {
                while f.li < ix_count(&f.lines) {
                    if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                    let Some(ix) = ix_at(&f.lines, f.li) else { break; };
                    let Some(inp) = f.inputs.inputs().first() else { break; };
                    line_bytes(&inp.data, &ix, &mut f.cur)?;
                    ctx.charge_work(1u64.saturating_add((ix.end.saturating_sub(ix.start)).div_ceil(256)))?;
                    if f.run_len > 0 && same_line(f.fold, &f.run_first, &f.cur) {
                        f.run_len = f.run_len.saturating_add(1);
                    } else {
                        emit_run(&mut f.out_buf, &f.run_first, f.run_len, f.count, f.repeated, f.unique)?;
                        f.run_first.clear();
                        f.run_first.try_extend_from_slice(&f.cur)?;
                        f.run_len = 1;
                    }
                    f.li = f.li.saturating_add(1);
                }
                if f.li >= ix_count(&f.lines) { emit_run(&mut f.out_buf, &f.run_first, f.run_len, f.count, f.repeated, f.unique)?; }
            }
            if f.output.is_none() { support::check_out_cap(ctx, "uniq", f.out_buf.len())?; }
            f.phase = if f.output.is_some() && !f.inputs.any_failed() { 2 } else { 4 };
        }
        if f.phase == 2 {
            if f.write.is_none() {
                let mut data = KBytes::new_in(ctx.live_budget());
                let mut pos = 0u64;
                let mut buf = [0u8; BYTE_CHUNK];
                while pos < f.out_buf.len() {
                    let n = f.out_buf.read_at(pos, &mut buf);
                    if n == 0 { break; }
                    data.try_extend_from_slice(buf.get(..n).unwrap_or(b""))?;
                    pos = pos.saturating_add(n as u64);
                }
                let path = match f.output.as_ref() { Some(o) => o.try_clone()?, None => bytes_in(b"", ctx.live_budget())? };
                f.write = Some(VfsAccess::write_all(ctx, &path, &data, false, true, None, None)?);
            }
            if let Some(write) = f.write.as_mut() {
                match write.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(poll),
                    VfsPoll::Ready(res) => match res {
                        Ok(_) => {}
                        Err(Code::NoSpace) => return Err(Fail::Mem(MemError::Ceiling)),
                        Err(code) => {
                            f.write_failed = true;
                            let out = f.output.as_ref().map_or(b"".as_slice(), KBytes::as_slice);
                            support::write_stderr_parts(ctx, &[b"uniq: cannot write '", out, b"': ", reason(code).as_bytes(), b"\n"])?;
                        }
                    },
                }
            }
            f.phase = 5;
        }
        if f.phase == 4 {
            if matches!(support::flush_chunks(ctx, &f.out_buf, &mut f.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
            f.phase = 5;
        }
        if f.phase == 5 {
            f.inputs.write_failures(ctx)?;
            let failed = f.inputs.any_failed() || f.write_failed;
            return Ok(CmdPoll::Done(i32::from(failed)));
        }
        Ok(CmdPoll::Yield)
}

#[cfg(test)]
mod tests {
    use super::same_line;

    #[test]
    fn fold_shapes() -> Result<(), &'static str> {
        let cases: [(bool, &[u8], &[u8], bool); 7] = [
            (true, "É".as_bytes(), "é".as_bytes(), true),
            (false, "É".as_bytes(), "é".as_bytes(), false),
            (true, "İ".as_bytes(), "i\u{307}".as_bytes(), true),
            (true, b"AbC", b"aBc", true),
            (true, b"ab", b"aB\n", false),
            (true, &[0xff, b'A'], &[0xff, b'a'], true),
            (true, &[0xff, b'A'], &[0xff, b'b'], false),
        ];
        for (fold, a, b, want) in cases {
            let got = same_line(fold, a, b);
            if got != want { return Err("fold mismatch"); }
            if same_line(fold, b, a) != want { return Err("fold asymmetry"); }
        }
        Ok(())
    }
}
