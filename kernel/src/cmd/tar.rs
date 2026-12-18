use super::parts::tar_args::{self as args, Compression, Operation, Options, Parsed, Parser};
use super::parts::tar_change::{self as change, Limits};
use super::parts::tar_create::{Create, Error, Lists};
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
use crate::inflate;
use super::parts::{bz_read, bz_write, deflate};
use crate::mem::{KBox, KBytes, KVec, MemError};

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

enum Codec {
    Gzip(deflate::Encoder),
    Gunzip(inflate::Decoder),
    Bzip(bz_write::Encoder),
    Bunzip(bz_read::Decoder),
}

fn bzip_error(e: bz_read::Error, bound: &str) -> Error {
    match e {
        bz_read::Error::Memory(m) => m.into(),
        bz_read::Error::Limit => limit(bound),
        bz_read::Error::Invalid => INVALID,
    }
}

impl From<deflate::Error> for Error {
    fn from(e: deflate::Error) -> Self {
        match e {
            deflate::Error::Memory(m) => m.into(),
            deflate::Error::Limit => limit(COMPRESSED),
            deflate::Error::Field => INVALID,
        }
    }
}

impl Codec {
    #[inline(never)]
    fn step(&mut self, ctx: &mut CmdCtx<'_>, input: &[u8]) -> Result<bool, Error> {
        // The caller has already paid for the first tick. Account for the
        // rest before propagating a codec failure or exposing any output.
        let mut left = 64;
        let result = match self {
            Self::Gzip(enc) => enc.poll(input, &mut left).map_err(Error::from),
            Self::Gunzip(dec) => dec.poll(input, &mut left).map_err(|e| match e {
                inflate::Error::Memory(m) => m.into(),
                inflate::Error::OutputLimit => limit(SIZE),
                _ => Error::Usage("tar: Decompression failed: \n"),
            }),
            Self::Bzip(enc) => enc.poll(input, &mut left).map_err(|e| bzip_error(e, COMPRESSED)),
            Self::Bunzip(dec) => dec.poll(input, &mut left).map_err(|e| bzip_error(e, SIZE)),
        };
        let extra = 63u64.saturating_sub(left);
        ctx.fiber.burn_ticks(extra);
        ctx.charge_work(extra)?;
        result
    }

    #[inline(never)]
    fn finish(self) -> Option<KBytes> {
        match self {
            Self::Gzip(enc) => enc.into_output(),
            Self::Gunzip(dec) => dec.into_output(),
            Self::Bzip(enc) => enc.finish(),
            Self::Bunzip(dec) => dec.finish(),
        }
    }
}

enum Stage {
    Codec(KBox<Codec>),
    Args(Parser, KVec<KBytes>),
    Help(usize),
    Create(Create, Option<Cursor>),
    Splice(change::Splice),
    Publish(usize, Option<VfsAccess>),
    Load(Option<VfsAccess>),
    Lists(Lists),
    Read(Reader, Option<Member>),
}

struct Tar {
    opts: Options,
    stage: Stage,
    extract: Option<Extract>,
    data: KBytes,
    caps: Limits,
    compressed: u64,
    status: i32,
}

fn start(ctx: &mut CmdCtx<'_>, words: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let opts = Options::new(ctx.live_budget(), cap(ctx, COUNT));
    let caps = Limits { archive: cap(ctx, SIZE), entry: cap(ctx, "maxArchiveEntryBytes"), entries: cap(ctx, COUNT) };
    finish_frame(ctx, Tar {
        opts, extract: None, stage: Stage::Args(Parser::default(), words), data: KBytes::new_in(ctx.live_budget()),
        caps, compressed: cap(ctx, COMPRESSED), status: 0,
    })
}

impl CmdFrame for Tar {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        match self.drive(ctx, outcome) {
            Ok(p) => return Ok(p),
            Err(Error::Limit(e)) => return Err(e),
            Err(Error::Usage(s)) => write_stderr_parts(ctx, &[s.as_bytes()])?,
            Err(Error::Source(Code::NotFound)) => {
                let path = if matches!(self.stage, Stage::Read(..)) {
                    self.opts.directory.as_deref().unwrap_or(b".")
                } else { self.path() };
                write_stderr_parts(ctx, &[b"tar: ", path, change::MISSING.as_bytes()])?;
            }
            Err(Error::Source(code)) => write_stderr_parts(ctx, &[b"tar: ", code.name().as_bytes(), b"\n"])?,
        }
        Ok(CmdPoll::Done(2))
    }
}

#[inline(never)]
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
    #[inline(never)]
    fn convert(&mut self, ctx: &CmdCtx<'_>) -> Result<(), Error> {
        let b = ctx.live_budget();
        let codec = match (self.opts.compression, self.opts.writing()) {
            (Compression::Gzip, true) => Codec::Gzip(deflate::Encoder::new(b, 6, self.compressed)?),
            (Compression::Gzip, false) => Codec::Gunzip(inflate::Decoder::new(b, self.caps.archive)),
            (Compression::Bzip2, true) => Codec::Bzip(bz_write::Encoder::new(
                b, self.data.len(), self.compressed.min(usize::MAX as u64) as usize,
            )),
            (Compression::Bzip2, false) => {
                if !self.data.starts_with(b"BZh") {
                    return Err(Error::Usage("tar: Not bzip data: bad magic\n"));
                }
                if !matches!(self.data.get(3), Some(b'1'..=b'9')) {
                    return Err(Error::Usage("tar: Not bzip data: level out of range\n"));
                }
                Codec::Bunzip(bz_read::Decoder::new(b, self.caps.archive))
            }
            _ => return Err(INVALID),
        };
        self.stage = Stage::Codec(KBox::try_new_in(codec, b).map_err(|(_, e)| e)?);
        Ok(())
    }

    fn path(&self) -> &[u8] {
        self.opts.archive.as_deref().unwrap_or_default()
    }

    #[inline(never)]
    fn load(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<Option<CmdPoll>, Error> {
        let Stage::Load(access) = &mut self.stage else { return Err(INVALID); };
        let mut buf = [0; BYTE_CHUNK];
        let bytes;
        let (part, end) = if let Some(read) = access {
            match read.poll(ctx, outcome)? {
                VfsPoll::Pending(p) => return Ok(Some(p)),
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
        if !end { return Ok(None); }
        if self.opts.operation == Some(Operation::Extract) {
            self.extract = Some(Extract::new(ctx, if plain { 0 } else { len })?);
        }
        if !plain { self.convert(ctx)?; return Ok(None); }
        self.stage = if self.opts.writing() {
            let c = self.caps;
            let index = (self.opts.operation == Some(Operation::Update))
                .then(|| Cursor::new(ctx.live_budget(), c.archive, c.entry, c.entries));
            Stage::Create(Create::new(ctx)?, index)
        } else { Stage::Lists(Lists::default()) };
        Ok(None)
    }

    #[inline(never)]
    fn create(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<Option<CmdPoll>, Error> {
        let Stage::Create(create, index) = &mut self.stage else { return Err(INVALID); };
        if let Some(cursor) = index {
            match cursor.next(&self.data, &mut 1)? {
                Step::Member(m) => {
                    create.archived.try_insert(m.header.name, m.header.mtime)?;
                }
                Step::End(_) => *index = None,
                Step::Yield => {}
            }
            return Ok(None);
        }
        self.status = match create.poll(ctx, &mut self.opts, outcome)? {
            Some(CmdPoll::Done(code)) => code,
            Some(p) => return Ok(Some(p)),
            None => 0,
        };
        let Stage::Create(create, _) = core::mem::replace(&mut self.stage, Stage::Publish(0, None))
            else { return Err(INVALID); };
        let Some(added) = create.finish() else { return Ok(Some(CmdPoll::Done(self.status))); };
        if self.opts.operation == Some(Operation::Create) {
            self.data = added;
            if self.opts.compression != Compression::Plain { self.convert(ctx)?; }
        } else {
            let old = core::mem::replace(&mut self.data, KBytes::new_in(ctx.live_budget()));
            self.stage = Stage::Splice(change::Splice::new(&mut self.opts, Some(old), added, self.caps)?);
        }
        Ok(None)
    }

    #[inline(never)]
    fn publish(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<Option<CmdPoll>, Error> {
        let Stage::Publish(pos, access) = &mut self.stage else { return Err(INVALID); };
        let end = pos.saturating_add(BYTE_CHUNK).min(self.data.len());
        let part = self.data.get(*pos..end).ok_or(INVALID)?;
        if self.opts.stdio() {
            if *pos == 0 && !ctx.fiber.out_len_ok(self.data.len() as u64) {
                return Err(Fail::Output.into());
            }
            ctx.stdout(part)?;
        } else {
            if access.is_none() {
                let path = self.opts.archive.as_deref().ok_or(INVALID)?;
                *access = Some(VfsAccess::write_all(ctx, path, part, *pos != 0, false, None, None)?);
            }
            // Check the full replacement against volume quota before truncating.
            let write = access.as_mut().ok_or(INVALID)?;
            if *pos == 0 { ctx.vfs().reserve_write(self.data.len() as u64); }
            let reply = write.poll(ctx, outcome);
            if *pos == 0 { ctx.vfs().reserve_write(u64::MAX); }
            match reply? {
                VfsPoll::Pending(p) => return Ok(Some(p)),
                VfsPoll::Ready(r) => {
                    if !matches!(r?, VfsReply::None) { return Err(INVALID); }
                }
            }
            *access = None;
        }
        *pos = end;
        if end == self.data.len() { return Ok(Some(CmdPoll::Done(self.status))); }
        Ok(None)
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
                        if self.opts.stdio() {
                            match self.opts.operation {
                                Some(Operation::Append) => return Err(Error::Usage("tar: Cannot append to stdin/stdout\n")),
                                Some(Operation::Update) => return Err(Error::Usage("tar: Cannot update stdin/stdout\n")),
                                _ => {}
                            }
                        }
                        if !self.opts.stdio() && ctx.cwd().len().saturating_add(self.path().len()) > NAME_MAX {
                            return Err(Code::Invalid.into());
                        }
                        if self.opts.operation == Some(Operation::Create) {
                            self.opts.compression = change::select(&self.opts, None, self.compressed)?;
                            self.stage = Stage::Create(Create::new(ctx)?, None);
                            continue;
                        }
                        self.stage = Stage::Load(if self.opts.stdio() { None } else {
                            Some(VfsAccess::read_chunk(ctx, self.path(), u64::MAX, BYTE_CHUNK as u32)?)
                        });
                    }
                    Err(e) => return argument_error(ctx, words, e),
                },
                Stage::Load(..) => {
                    if let Some(p) = self.load(ctx, outcome.take())? { return Ok(p); }
                }
                Stage::Create(..) => {
                    if let Some(p) = self.create(ctx, outcome.take())? { return Ok(p); }
                }
                Stage::Codec(codec) => {
                    if !codec.step(ctx, &self.data)? { continue; }
                    let next = if self.opts.writing() { Stage::Publish(0, None) }
                        else { Stage::Lists(Lists::default()) };
                    let Stage::Codec(done) = core::mem::replace(&mut self.stage, next)
                        else { return Err(INVALID); };
                    self.data = done.into_inner().finish().ok_or(INVALID)?;
                }
                Stage::Splice(splice) => {
                    if !splice.poll(&mut 1)? { continue; }
                    let Stage::Splice(done) = core::mem::replace(&mut self.stage, Stage::Publish(0, None))
                        else { return Err(INVALID); };
                    self.data = done.into_output().ok_or(INVALID)?;
                }
                Stage::Publish(..) => {
                    if let Some(p) = self.publish(ctx, outcome.take())? { return Ok(p); }
                }
                Stage::Lists(lists) => {
                    if let Some(p) = lists.poll(ctx, &mut self.opts, outcome.take())? { return Ok(p); }
                    let c = self.caps;
                    let cursor = Cursor::new(ctx.live_budget(), c.archive, c.entry, c.entries);
                    self.stage = Stage::Read(Reader::new(cursor), None);
                }
                Stage::Read(reader, pending) => {
                    if let Some(m) = pending {
                        if let Some(x) = &mut self.extract {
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
