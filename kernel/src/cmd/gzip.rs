use super::parts::{deflate, gz_options::{Dialect, Options, Problem, Report}};
use super::{finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail,
    KBox, KBytes, KChunks, KVec, MemError, Outcome};
use crate::fiber::BYTE_CHUNK;
use crate::{inflate, limits};

pub const SPEC: &[CommandSpec] = &[
    CommandSpec { name: "gzip", kind: CommandKind::Standard,
        flags: &["-c", "-d", "-f", "-k", "-l", "-n", "-q", "-r", "-t", "-v", "-1", "-9"],
        start: |ctx, args| start(ctx, args, Dialect::Gzip),
    },
    CommandSpec { name: "gunzip", kind: CommandKind::Standard, flags: &["-c", "-f", "-k", "-q", "-v"],
        start: |ctx, args| start(ctx, args, Dialect::Gunzip),
    },
    CommandSpec { name: "zcat", kind: CommandKind::Standard, flags: &["-f", "-q", "-v"],
        start: |ctx, args| start(ctx, args, Dialect::Zcat),
    },
];

enum Codec { Encode(deflate::Encoder), Decode(inflate::Decoder) }

enum Phase { Parse, Collect, Code, Send, Error(&'static [u8]) }

struct Gzip {
    args: KVec<KBytes>,
    opts: Options,
    phase: Phase,
    chunks: KChunks,
    input: KBytes,
    codec: Option<KBox<Codec>>,
    output: KBytes,
    written: usize,
    report: Report,
    cap: usize,
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>, dialect: Dialect) -> Result<CmdPoll, Fail> {
    let b = ctx.live_budget();
    finish_frame(ctx, Gzip {
        args, opts: Options::new(dialect, b), phase: Phase::Parse,
        chunks: KChunks::new_in(b), input: KBytes::new_in(b), codec: None,
        output: KBytes::new_in(b), written: 0, report: Report::default(), cap: limits::I_OUTPUT_SIZE,
    })
}

fn limit(i: usize) -> Fail {
    MemError::Limit(limits::id_of_index(i)).into()
}

fn encode_error(e: deflate::Error, cap: usize) -> Fail {
    match e {
        deflate::Error::Memory(m) => m.into(),
        deflate::Error::Limit => limit(cap),
        deflate::Error::Field => Fail::Output,
    }
}

impl Gzip {
    #[inline(never)]
    fn begin(&mut self, ctx: &CmdCtx<'_>, max: u64) -> Result<(), Fail> {
        let b = ctx.live_budget();
        let codec = if self.opts.decompress {
            Codec::Decode(inflate::Decoder::new(b, max))
        } else {
            Codec::Encode(deflate::Encoder::new(b, self.opts.level, max)
                .map_err(|e| encode_error(e, self.cap))?)
        };
        self.codec = Some(KBox::try_new_in(codec, b).map_err(|(_, e)| e)?);
        self.phase = Phase::Code;
        Ok(())
    }

    #[inline(never)]
    fn code(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        use inflate::Error::*;
        let codec = self.codec.as_deref_mut().ok_or(Fail::Output)?;
        let mut fuel = BYTE_CHUNK as u64;
        let result = match codec {
            Codec::Encode(e) => e.poll(&self.input, &mut fuel).map_err(|e| encode_error(e, self.cap)),
            Codec::Decode(d) => match d.poll(&self.input, &mut fuel) {
                Ok(done) => Ok(done),
                Err(Memory(m)) => Err(m.into()),
                Err(OutputLimit) => Err(limit(self.cap)),
                Err(e) => {
                    self.phase = Phase::Error(match e {
                        Checksum => b"incorrect data check",
                        Size => b"incorrect length check",
                        Truncated => b"unexpected end of file",
                        _ => b"not in gzip format",
                    });
                    Ok(false)
                }
            },
        };
        ctx.charge_work(BYTE_CHUNK as u64 - fuel)?;
        if result? {
            self.output = match self.codec.take().ok_or(Fail::Output)?.into_inner() {
                Codec::Encode(e) => e.into_output(),
                Codec::Decode(d) => d.into_output(),
            }.ok_or(Fail::Output)?;
            self.phase = Phase::Send;
        }
        Ok(())
    }
}

impl CmdFrame for Gzip {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            match self.phase {
                Phase::Parse => {
                    if let Some(p) = self.opts.poll(ctx, &self.args)? { return Ok(p); }
                    core::mem::swap(&mut self.chunks, ctx.stdin());
                    self.phase = Phase::Collect;
                }
                Phase::Error(msg) => {
                    if self.report.failure(ctx, &self.opts, b"-", Problem::Format(msg))? {
                        return Ok(CmdPoll::Done(1));
                    }
                    return Ok(CmdPoll::Yield);
                }
                _ if ctx.should_yield() => return Ok(CmdPoll::Yield),
                Phase::Collect if !self.chunks.is_empty() => {
                    ctx.charge_work(1)?;
                    let mut r = Ok(());
                    self.chunks.drain_front(BYTE_CHUNK, |s| {
                        if r.is_ok() { r = self.input.try_extend_from_slice(s); }
                    });
                    r?;
                }
                Phase::Collect => self.begin(ctx, ctx.limits().vals[limits::I_OUTPUT_SIZE])?,
                Phase::Code => self.code(ctx)?,
                Phase::Send => {
                    let rest = self.output.get(self.written..).ok_or(Fail::Output)?;
                    if rest.is_empty() { return Ok(CmdPoll::Done(0)); }
                    let chunk = rest.get(..BYTE_CHUNK).unwrap_or(rest);
                    ctx.charge_work(1)?;
                    ctx.stdout(chunk)?;
                    self.written += chunk.len();
                }
            }
        }
    }
}
