use super::parts::tar_args::{self as args, Compression, Operation, Options, Parsed, Parser};
use super::parts::tar_change::{self as change, Limits};
use super::parts::tar_create::{Error, Lists};
use super::parts::tar_extract::Extract;
use super::parts::tar_list::{self as list, Cursor, Member, Reader, Step};
use super::parts::tar_target;
use super::{VfsAccess, VfsPoll, VfsReply};
use super::parts::tar_header::NAME_MAX;
use super::support::{self, write_stderr_parts};
use super::{finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Outcome};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::fs::Code;
use crate::limits;
use crate::mem::{KBytes, KVec, MemError};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "tar", kind: CommandKind::Standard,
    flags: &["-c", "-x", "-t", "-f", "-z", "-j", "-v", "-C", "--exclude"], start,
}];

const COUNT: &str = "maxArchiveEntries";

const SIZE: &str = "maxArchiveBytes";
const COMPRESSED: &str = "maxArchiveCompressedBytes";
const INVALID: Error = Error::Usage("tar: Invalid tar archive format\n");

fn limit(name: &str) -> Error {
    limits::index_of(name).map_or(INVALID, |i| MemError::Limit(limits::id_of_index(i)).into())
}

impl From<list::Error> for Error {
    fn from(e: list::Error) -> Self {
        match e {
            list::Error::Entries => limit(COUNT),
            list::Error::Output => Fail::Output.into(),
            list::Error::Header(h) => match Self::from(h) {
                Self::Source(_) => INVALID,
                other => other,
            }
        }
    }
}

impl From<change::Error> for Error {
    fn from(e: change::Error) -> Self {
        match e {
            change::Error::Usage(s) => Self::Usage(s),
            change::Error::Archive(e) => e.into(),
            change::Error::CompressedLimit => limit(COMPRESSED),
            change::Error::Missing => Code::NotFound.into(),
        }
    }
}

impl From<tar_target::Error> for Error {
    fn from(e: tar_target::Error) -> Self {
        match e {
            tar_target::Error::Refused(c) => c.into(),
            tar_target::Error::Limit(e) => e.into(),
        }
    }
}

fn cap(ctx: &CmdCtx<'_>, name: &str) -> u64 {
    limits::index_of(name).and_then(|i| ctx.limits().vals.get(i)).copied().unwrap_or(0)
}

enum Stage {
    Args(Parser, KVec<KBytes>),
    Help(usize),
    Load(Option<VfsAccess>),
    Lists(Lists),
    Read(Reader, Option<Extract>, Option<Member>),
}

struct Tar {
    opts: Options,
    stage: Stage,
    data: KBytes,
    caps: Limits,
    compressed: u64,
}

fn start(ctx: &mut CmdCtx<'_>, words: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let opts = Options::new(ctx.live_budget(), cap(ctx, COUNT));
    let caps = Limits { archive: cap(ctx, SIZE), entry: cap(ctx, "maxArchiveEntryBytes"), entries: cap(ctx, COUNT) };
    finish_frame(ctx, Tar {
        opts, stage: Stage::Args(Parser::default(), words), data: KBytes::new_in(ctx.live_budget()),
        caps, compressed: cap(ctx, COMPRESSED),
    })
}

impl CmdFrame for Tar {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        match self.drive(ctx, outcome) {
            Ok(p) => return Ok(p),
            Err(Error::Limit(e)) => return Err(e),
            Err(Error::Usage(s)) => write_stderr_parts(ctx, &[s.as_bytes()])?,
            Err(Error::Source(Code::NotFound)) => {
                write_stderr_parts(ctx, &[b"tar: ", self.path(), change::MISSING.as_bytes()])?;
            }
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

    fn drive(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Error> {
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
                        if self.opts.writing() { return Err(Code::Unsupported.into()); }
                        self.stage = Stage::Load(if self.opts.stdio() { None } else {
                            Some(VfsAccess::read_chunk(ctx, self.path(), u64::MAX, BYTE_CHUNK as u32)?)
                        });
                    }
                    Err(e) => return argument_error(ctx, words, e),
                },
                Stage::Load(access) => {
                    let mut buf = [0; BYTE_CHUNK];
                    let bytes;
                    let (part, end) = if let Some(read) = access {
                        match read.poll(ctx, outcome.take())? {
                            VfsPoll::Pending(p) => return Ok(p),
                            VfsPoll::Ready(r) => {
                                let VfsReply::Chunk(b, end) = r? else { return Err(INVALID); };
                                bytes = b;
                                (bytes.as_slice(), end)
                            }
                        }
                    } else {
                        let n = ctx.stdin().read_at(self.data.len() as u64, &mut buf);
                        (buf.get(..n).ok_or(INVALID)?, n < BYTE_CHUNK)
                    };
                    if self.data.is_empty() {
                        self.opts.compression = change::select(&self.opts, Some(part), self.compressed)?;
                    }
                    let plain = self.opts.compression == Compression::Plain;
                    let len = (self.data.len() as u64).saturating_add(part.len() as u64);
                    if len > if plain { self.caps.archive } else { self.compressed } {
                        return Err(limit(if plain { SIZE } else { COMPRESSED }));
                    }
                    self.data.try_extend_from_slice(part)?;
                    if !end { continue; }
                    if !plain { return Err(Code::Unsupported.into()); }
                    self.stage = Stage::Lists(Lists::default());
                }
                Stage::Lists(lists) => {
                    if let Some(p) = lists.poll(ctx, &mut self.opts, outcome.take())? { return Ok(p); }
                    let c = self.caps;
                    let cursor = Cursor::new(ctx.live_budget(), c.archive, c.entry, c.entries);
                    let extract = if self.opts.operation == Some(Operation::Extract) {
                        Some(Extract::new(ctx, 0)?)
                    } else { None };
                    self.stage = Stage::Read(Reader::new(cursor), extract, None);
                }
                Stage::Read(reader, extract, pending) => {
                    if let Some(m) = pending {
                        if let Some(x) = extract {
                            let part = self.data.get(m.data.clone()).ok_or(INVALID)?;
                            if !x.poll(ctx, &self.opts, &m.header, part)? { return Ok(CmdPoll::Yield); }
                        } else {
                            let line = m.listing(self.opts.verbose, ctx.limits().vals[limits::I_OUTPUT_SIZE])?;
                            ctx.stdout(&line)?;
                        }
                        *pending = None;
                    } else {
                        match reader.next(&self.data, &self.opts, &mut 1)? {
                            Step::Yield => continue,
                            Step::Member(m) => *pending = Some(m),
                            Step::End(_) => return Ok(CmdPoll::Done(0)),
                        }
                    }
                }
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
