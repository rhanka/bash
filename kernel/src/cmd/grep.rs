use super::{CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
use crate::fiber::{io, BYTE_CHUNK};
use crate::fs::Code;
use crate::regex::{BreDialect, CompiledRegex, MatchError, PikeSearch, RegexError, RegexMode::Basic};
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
        io::charge_resolve(ctx, &operand)?;
        match ctx.vfs().resolve(ctx.cwd(), &operand) {
            Ok(path) => Some((operand, path)),
            Err(code) => return file_error(ctx, &operand, code),
        }
    } else {
        None
    };
    let mut grep = Grep {
        regex, file, offset: 0, line: KBytes::new_in(ctx.live_budget()), number: 1, matched: false,
        input: [0; BYTE_CHUNK], pos: 0, len: 0, eof: false, output: None, search: None,
    };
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
    input: [u8; BYTE_CHUNK],
    pos: usize,
    len: usize,
    eof: bool,
    output: Option<usize>,
    search: Option<PikeSearch>,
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
    fn start_line_match(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        ctx.charge_work(1)?;
        self.search = Some(self.regex.start_match(ctx.live_budget())?);
        Ok(())
    }

    fn match_line(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let search = self.search.as_mut().expect("line matcher");
        let mut charge = |units| ctx.fiber.charge_work(units).map_err(|_| ());
        let result = self.regex.is_match_window(&self.line, search, BYTE_CHUNK, ctx.live_budget(), &mut charge);
        let Some(matched) = result.map_err(|err| match err {
            MatchError::Mem(err) => Fail::Mem(err),
            _ => Fail::Work,
        })? else { return Ok(()) };
        self.search = None;
        if matched {
            let prefix = fmt_in(ctx.live_budget(), |out| write!(out, "{}:", self.number))?;
            ctx.stdout(prefix.as_bytes())?;
            if !ctx.fiber.out_len_ok(self.line.len() as u64) {
                return Err(Fail::Output);
            }
            self.matched = true;
            self.output = Some(0);
        } else {
            self.consume_line();
        }
        Ok(())
    }

    fn consume_line(&mut self) {
        self.number += 1;
        self.line.clear();
    }
}

impl CmdFrame for Grep {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if outcome.is_none() && ctx.should_yield() {
                return Ok(CmdPoll::Yield);
            }
            if self.search.is_some() {
                self.match_line(ctx)?;
            } else if let Some(pos) = self.output {
                if pos == self.line.len() {
                    ctx.stdout(b"\n")?;
                    self.output = None;
                    self.consume_line();
                } else {
                    let end = (pos + BYTE_CHUNK).min(self.line.len());
                    ctx.stdout(&self.line[pos..end])?;
                    self.output = Some(end);
                }
            } else if self.pos < self.len {
                let remaining = &self.input[self.pos..self.len];
                let end = remaining.iter().position(|&b| b == b'\n').unwrap_or(remaining.len());
                self.line.try_extend_from_slice(&remaining[..end])?;
                self.pos += end;
                if self.pos < self.len {
                    self.pos += 1;
                    self.start_line_match(ctx)?;
                }
            } else if self.eof {
                if self.line.is_empty() {
                    return Ok(CmdPoll::Done(i32::from(!self.matched)));
                }
                self.start_line_match(ctx)?;
            } else {
                self.len = if let Some((operand, path)) = &self.file {
                    if outcome.is_none() {
                        io::charge_path(ctx, path.len())?;
                    }
                    let read = io::read_file(ctx, path, self.offset, outcome.take());
                    let bytes = match read {
                        Ok(io::Read::Local(ref bytes)) => bytes.as_slice(),
                        Ok(io::Read::Mounted(bytes)) => bytes,
                        Ok(io::Read::Host(req)) => return Ok(CmdPoll::Host(req)),
                        Err(code) => return file_error(ctx, operand, code),
                    };
                    self.input[..bytes.len()].copy_from_slice(bytes);
                    bytes.len()
                } else {
                    let len = ctx.stdin().read_at(0, &mut self.input);
                    ctx.stdin().drain_front(len, |_| {});
                    len
                };
                self.eof = self.len < BYTE_CHUNK;
                self.pos = 0;
                self.offset += self.len as u64;
                ctx.charge_work(self.len as u64)?;
            }
        }
    }
}
