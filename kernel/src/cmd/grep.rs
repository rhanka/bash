use super::{CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
use crate::fiber::{io, BYTE_CHUNK};
use crate::fs::Code;
use crate::regex::{BreDialect, CompiledRegex, MatchError, RegexError, RegexMode::Basic};
use crate::util::fmt_in;
use core::fmt::Write;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "grep", kind: CommandKind::Standard, flags: &["-n"], start }];

fn start(ctx: &mut CmdCtx<'_>, mut args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let pattern = match args.as_slice() {
        [flag, pattern] | [flag, pattern, _] if flag.as_slice() == b"-n" => pattern,
        _ => return Ok(CmdPoll::Done(2)),
    };
    ctx.charge_work(pattern.len() as u64 + 1)?;
    let budget = ctx.live_budget();
    let regex =
        match CompiledRegex::compile(pattern, Basic(BreDialect::Grep), Default::default(), Default::default(), budget) {
            Ok(regex) => regex,
            Err(RegexError::Mem(err)) => return Err(err.into()),
            Err(_) => return diagnostic(ctx, &[b"invalid regular expression: ", pattern], 2),
        };
    let file = if args.len() == 3 {
        let operand = args.remove(2);
        match ctx.vfs().resolve(ctx.cwd(), &operand) {
            Ok(path) => Some((operand, path)),
            Err(code) => return file_error(ctx, &operand, code),
        }
    } else {
        None
    };
    let mut grep = Grep { regex, file, offset: 0, line: KBytes::new_in(budget), number: 1, matched: false };
    let poll = grep.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let frame = KBox::try_new_in(grep, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(crate::kbox_unsize!(frame, dyn CmdFrame));
    }
    Ok(poll)
}

struct Grep {
    regex: CompiledRegex,
    file: Option<(KBytes, KBytes)>,
    offset: u64,
    line: KBytes,
    number: u64,
    matched: bool,
}

fn diagnostic(ctx: &mut CmdCtx<'_>, parts: &[&[u8]], status: i32) -> Result<CmdPoll, Fail> {
    ctx.stderr(b"grep: ")?;
    for part in parts {
        ctx.stderr(part)?;
    }
    ctx.stderr(b"\n")?;
    Ok(CmdPoll::Done(status))
}

fn file_error(ctx: &mut CmdCtx<'_>, operand: &[u8], code: Code) -> Result<CmdPoll, Fail> {
    match code {
        Code::NoSpace => Err(crate::mem::MemError::Ceiling.into()),
        Code::IsDirectory => diagnostic(ctx, &[operand, b": Is a directory"], 1),
        _ => diagnostic(ctx, &[operand, b": No such file or directory"], 2),
    }
}

impl Grep {
    fn finish_line(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let mut charge = |units| ctx.fiber.charge_work(units).map_err(|_| ());
        let matched = self.regex.is_match(&self.line, ctx.live_budget(), &mut charge);
        if matched.map_err(|err| match err {
            MatchError::Mem(err) => Fail::Mem(err),
            _ => Fail::Work,
        })? {
            let prefix = fmt_in(ctx.live_budget(), |out| write!(out, "{}:", self.number))?;
            ctx.stdout(prefix.as_bytes())?;
            ctx.stdout(&self.line)?;
            ctx.stdout(b"\n")?;
            self.matched = true;
        }
        self.number += 1;
        self.line.clear();
        Ok(())
    }
}

impl CmdFrame for Grep {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let mut stdin = [0; BYTE_CHUNK];
        loop {
            if outcome.is_none() && ctx.should_yield() {
                return Ok(CmdPoll::Yield);
            }
            let read;
            let bytes = if let Some((operand, path)) = &self.file {
                read = io::read_file(ctx, path, self.offset, outcome.take());
                match read {
                    Ok(io::Read::Local(ref bytes)) => bytes.as_slice(),
                    Ok(io::Read::Mounted(bytes)) => bytes,
                    Ok(io::Read::Host(req)) => return Ok(CmdPoll::Host(req)),
                    Err(code) => return file_error(ctx, operand, code),
                }
            } else {
                let len = ctx.stdin().read_at(0, &mut stdin);
                ctx.stdin().drain_front(len, |_| {});
                &stdin[..len]
            };
            self.offset += bytes.len() as u64;
            ctx.charge_work(bytes.len() as u64)?;
            for part in bytes.split_inclusive(|&byte| byte == b'\n') {
                let terminated = part.strip_suffix(b"\n");
                self.line.try_extend_from_slice(terminated.unwrap_or(part))?;
                if terminated.is_some() {
                    self.finish_line(ctx)?;
                }
            }
            if bytes.len() < BYTE_CHUNK {
                if !self.line.is_empty() {
                    self.finish_line(ctx)?;
                }
                return Ok(CmdPoll::Done(i32::from(!self.matched)));
            }
        }
    }
}
