use super::support::{self, lines::{index_lines, line_bytes}, Dash, Inputs};
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome, VfsAccess, VfsPoll};
use crate::fiber::BYTE_CHUNK;
use crate::fs::Code;
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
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
    let b = ctx.live_budget().clone();
    let mut frame = UniqFrame { inputs: Inputs::new(ctx, "uniq", in_ops, Dash::Stdin)?, phase: 0, li: 0, run_len: 0, count, repeated, unique, fold, run_first: KVec::new_in(&b), cur: KVec::new_in(&b), out_buf: KChunks::new_in(&b), written: 0, output, write: None, write_failed: false };
    let poll = frame.resume(ctx, None)?;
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

struct UniqFrame { inputs: Inputs, phase: u8, li: usize, run_len: u64, count: bool, repeated: bool, unique: bool, fold: bool, run_first: KVec<u8>, cur: KVec<u8>, out_buf: KChunks, written: u64, output: Option<KBytes>, write: Option<VfsAccess>, write_failed: bool }

impl UniqFrame {
    fn same_line(&self, a: &[u8], b: &[u8]) -> bool {
        a.len() == b.len() && a.iter().zip(b.iter()).all(|(&x, &y)| x == y || (self.fold && x.eq_ignore_ascii_case(&y)))
    }
}

impl CmdFrame for UniqFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if self.phase == 0 {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            self.phase = 1;
        }
        if self.phase == 1 {
            if let Some(inp) = self.inputs.inputs().first() {
                let lines = index_lines(&inp.data, &mut |u| ctx.charge_work(u))?;
                while self.li < lines.len() {
                    if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                    let Some(ix) = lines.get(self.li) else { break; };
                    line_bytes(&inp.data, ix, &mut self.cur)?;
                    ctx.charge_work(1u64.saturating_add((ix.end.saturating_sub(ix.start)).div_ceil(256)))?;
                    if self.run_len > 0 && self.same_line(&self.run_first, &self.cur) {
                        self.run_len = self.run_len.saturating_add(1);
                    } else {
                        emit_run(&mut self.out_buf, &self.run_first, self.run_len, self.count, self.repeated, self.unique)?;
                        self.run_first.clear();
                        self.run_first.try_extend_from_slice(&self.cur)?;
                        self.run_len = 1;
                    }
                    self.li = self.li.saturating_add(1);
                }
                if self.li >= lines.len() { emit_run(&mut self.out_buf, &self.run_first, self.run_len, self.count, self.repeated, self.unique)?; }
            }
            if self.output.is_none() {
                let (out_cap, str_cap) = (ctx.limits().vals[I_OUTPUT_SIZE], ctx.limits().vals[I_STRING_LENGTH]);
                let (cap, cname) = if out_cap <= str_cap { (out_cap, "maxOutputSize") } else { (str_cap, "maxStringLength") };
                if self.out_buf.len() > cap { return Err(support::limit(ctx, "uniq", "output size", cap, true, cname)); }
                if !ctx.fiber.out_len_ok(self.out_buf.len()) { return Err(Fail::Output); }
            }
            self.phase = if self.output.is_some() && !self.inputs.any_failed() { 2 } else { 4 };
        }
        if self.phase == 2 {
            if self.write.is_none() {
                let mut data = KBytes::new_in(ctx.live_budget());
                let mut pos = 0u64;
                let mut buf = [0u8; BYTE_CHUNK];
                while pos < self.out_buf.len() {
                    let n = self.out_buf.read_at(pos, &mut buf);
                    if n == 0 { break; }
                    data.try_extend_from_slice(buf.get(..n).unwrap_or(b""))?;
                    pos = pos.saturating_add(n as u64);
                }
                let path = match self.output.as_ref() { Some(o) => o.try_clone()?, None => bytes_in(b"", ctx.live_budget())? };
                self.write = Some(VfsAccess::write_all(ctx, &path, &data, false, true, None, None)?);
            }
            if let Some(write) = self.write.as_mut() {
                match write.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(poll),
                    VfsPoll::Ready(Ok(_)) => {}
                    VfsPoll::Ready(Err(Code::NoSpace)) => return Err(Fail::Mem(MemError::Ceiling)),
                    VfsPoll::Ready(Err(code)) => {
                        self.write_failed = true;
                        let out = self.output.as_ref().map_or(b"".as_slice(), KBytes::as_slice);
                        support::write_stderr_parts(ctx, &[b"uniq: cannot write '", out, b"': ", reason(code).as_bytes(), b"\n"])?;
                    }
                }
            }
            self.phase = 5;
        }
        if self.phase == 4 {
            if matches!(support::flush_chunks(ctx, &self.out_buf, &mut self.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
            self.phase = 5;
        }
        if self.phase == 5 {
            self.inputs.write_failures(ctx)?;
            let failed = self.inputs.any_failed() || self.write_failed;
            return Ok(CmdPoll::Done(i32::from(failed)));
        }
        Ok(CmdPoll::Yield)
    }
}
