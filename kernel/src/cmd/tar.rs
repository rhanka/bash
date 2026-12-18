use super::parts::tar_args::{self as args, Options, Parsed, Parser};
use super::parts::tar_create::Error;
use super::parts::tar_header::NAME_MAX;
use super::support::{self, write_stderr_parts};
use super::{finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Outcome};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::fs::Code;
use crate::limits;
use crate::mem::{KBytes, KVec};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "tar", kind: CommandKind::Standard,
    flags: &["-c", "-x", "-t", "-f", "-z", "-j", "-v", "-C", "--exclude"], start,
}];

const COUNT: &str = "maxArchiveEntries";

fn cap(ctx: &CmdCtx<'_>, name: &str) -> u64 {
    limits::index_of(name).and_then(|i| ctx.limits().vals.get(i)).copied().unwrap_or(0)
}

enum Stage {
    Args(Parser, KVec<KBytes>),
    Help(usize),
}

struct Tar {
    opts: Options,
    stage: Stage,
}

fn start(ctx: &mut CmdCtx<'_>, words: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let opts = Options::new(ctx.live_budget(), cap(ctx, COUNT));
    finish_frame(ctx, Tar { opts, stage: Stage::Args(Parser::default(), words) })
}

impl CmdFrame for Tar {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        match self.drive(ctx, outcome) {
            Ok(p) => return Ok(p),
            Err(Error::Limit(e)) => return Err(e),
            Err(Error::Usage(s)) => write_stderr_parts(ctx, &[s.as_bytes()])?,
            Err(Error::Source(code)) => write_stderr_parts(ctx, &[b"tar: ", code.name().as_bytes(), b"\n"])?,
        }
        Ok(CmdPoll::Done(2))
    }
}

fn argument_error(ctx: &mut CmdCtx<'_>, words: &[KBytes], err: args::Error) -> Result<CmdPoll, Error> {
    match err {
        args::Error::Unknown(i) => {
            return Ok(support::unknown_option(ctx, "tar", words.get(i).ok_or(Code::Invalid)?)?);
        }
        args::Error::Invalid(i, offset) => {
            let rest = support::slice_loc(words, Some((i, offset)));
            return Ok(support::invalid_bundle_opt(ctx, "tar", rest)?);
        }
        args::Error::Missing(key) => {
            write_stderr_parts(ctx, &[b"tar: option requires an argument -- '", &[key], b"'\n"])?;
        }
        args::Error::Strip(a, value, b) => {
            write_stderr_parts(ctx, &[a.as_bytes(), &value, b.as_bytes()])?;
        }
        other => return Err(other.into()),
    }
    Ok(CmdPoll::Done(2))
}

impl Tar {
    fn path(&self) -> &[u8] {
        self.opts.archive.as_deref().unwrap_or_default()
    }

    fn drive(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Error> {
        loop {
            if outcome.is_none() && ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            match &mut self.stage {
                Stage::Args(parser, words) => match parser.poll(words, &mut self.opts, &mut 1) {
                    Ok(Parsed::Yield) => continue,
                    Ok(Parsed::Help) => {
                        if !ctx.fiber.out_len_ok(args::HELP.len() as u64) { return Err(Fail::Output.into()); }
                        self.stage = Stage::Help(0);
                    }
                    Ok(Parsed::Ready) => {
                        if !self.opts.stdio() && ctx.cwd().len().saturating_add(self.path().len()) > NAME_MAX {
                            return Err(Code::Invalid.into());
                        }
                        return Err(Code::Unsupported.into());
                    }
                    Err(e) => return argument_error(ctx, words, e),
                },
                Stage::Help(pos) => {
                    let text = args::HELP.as_bytes();
                    let end = (*pos + BYTE_CHUNK).min(text.len());
                    ctx.stdout(text.get(*pos..end).ok_or(Code::Invalid)?)?;
                    if end == text.len() { return Ok(CmdPoll::Done(0)); }
                    *pos = end;
                }
            }
        }
    }
}
