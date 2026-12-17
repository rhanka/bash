//! A18 produces an uncompressed archive. A9 and A13 own splicing, codecs and publication.
use super::tar_args::{self, List, Options, Selection};
use super::tar_header::{self as wire, Header, BLOCK, END, NAME_MAX};
use crate::cmd::{CmdCtx, CmdPoll, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::{Code, Kind, Ok_, Op, Stat};
use crate::limits::{self, I_INPUT_BYTES, I_TRAVERSAL_DEPTH, I_TRAVERSAL_ENTRIES};
use crate::mem::{Budget, KBytes, KChunks, KVec, MemError};
use crate::util::bytes_in;

pub(crate) enum Error {
    Limit(Fail),
    Usage(&'static str),
    Source(Code),
}

impl From<Fail> for Error {
    fn from(e: Fail) -> Self { Self::Limit(e) }
}
impl From<MemError> for Error {
    fn from(e: MemError) -> Self { Self::Limit(e.into()) }
}
impl From<Code> for Error {
    fn from(e: Code) -> Self {
        if e == Code::NoSpace { limit(limits::I_FS_BYTES) } else { Self::Source(e) }
    }
}

fn limit(index: usize) -> Error {
    MemError::Limit(limits::id_of_index(index)).into()
}

fn index(name: &str) -> Result<usize, Error> {
    limits::index_of(name).ok_or(Error::Source(Code::Invalid))
}

const COUNT: &str = "maxArchiveEntries";
const SIZE: &str = "maxArchiveBytes";
const ENTRY: &str = "maxArchiveEntryBytes";

impl From<wire::Error> for Error {
    fn from(e: wire::Error) -> Self {
        match e {
            wire::Error::Memory(m) => m.into(),
            wire::Error::ArchiveLimit => index(SIZE).map_or_else(|e| e, limit),
            wire::Error::EntryLimit => index(ENTRY).map_or_else(|e| e, limit),
            _ => Code::Invalid.into(),
        }
    }
}

struct Archive {
    bytes: KBytes,
    entries: u64,
    entry_cap: u64,
    // Reserve both terminator blocks, even if every source is excluded.
    body_cap: u64,
}

impl Archive {
    fn new(ctx: &CmdCtx<'_>) -> Result<Self, Error> {
        let caps = &ctx.limits().vals;
        let size = index(SIZE)?;
        Ok(Self {
            bytes: KBytes::new_in(ctx.live_budget()),
            entries: caps[index(COUNT)?],
            entry_cap: caps[index(ENTRY)?],
            body_cap: caps[size].checked_sub(END.len() as u64).ok_or_else(|| limit(size))?,
        })
    }

    fn claim(&mut self) -> Result<(), Error> {
        if self.entries == 0 { return Err(limit(index(COUNT)?)); }
        self.entries -= 1;
        Ok(())
    }

    /// Charge a PAX header as a separate record. Preflight the padded file
    /// before emitting any header or starting the data read.
    fn begin(&mut self, h: &Header) -> Result<(), Error> {
        let left = self.body_cap.saturating_sub(self.bytes.len() as u64);
        let payload = wire::next_offset(0, h.size, self.entry_cap, left)? as u64;
        let room = left - payload;
        if room < BLOCK as u64 { return Err(limit(index(SIZE)?)); }
        match wire::emit(h) {
            Ok(block) => self.bytes.try_extend_from_slice(&block)?,
            Err(wire::Error::NeedsPax) => {
                self.claim()?;
                let headers = wire::emit_extended(h, self.entry_cap, room)?;
                self.bytes.try_extend_from_slice(&headers)?;
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    fn pad(&mut self) -> Result<(), Error> {
        let n = wire::padding(self.bytes.len() as u64);
        self.bytes.try_extend_from_slice(&END[..n])?;
        Ok(())
    }
}

impl From<tar_args::Error> for Error {
    fn from(e: tar_args::Error) -> Self {
        match e {
            tar_args::Error::Memory(m) => m.into(),
            tar_args::Error::Entries => index(COUNT).map_or_else(|e| e, limit),
            tar_args::Error::Usage(message) => Self::Usage(message),
            _ => Code::Invalid.into(),
        }
    }
}

/// Also usable before listing/extracting. List paths refer to the original cwd.
#[derive(Default)]
pub(crate) struct Lists {
    exclude: bool,
    access: Option<VfsAccess>,
    parsing: Option<(List, KChunks)>,
    used: u64,
}

impl Lists {
    pub(crate) fn poll(
        &mut self, ctx: &mut CmdCtx<'_>, opts: &mut Options, mut outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Error> {
        loop {
            if outcome.is_none() && ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            if let Some((list, data)) = &mut self.parsing {
                if !list.poll(data, opts, &mut 1)? { continue; }
                self.parsing = None;
            } else if let Some(read) = &mut self.access {
                let reply = match read.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => return Ok(Some(p)),
                    VfsPoll::Ready(Err(Code::TooLarge)) => return Err(limit(I_INPUT_BYTES)),
                    VfsPoll::Ready(r) => r?,
                };
                let VfsReply::Bytes(data) = reply else { return Err(Code::Io.into()); };
                self.used += data.len();
                self.access = None;
                self.parsing = Some((List::new(ctx.live_budget(), self.exclude), data));
                continue;
            } else {
                let files = if self.exclude { &opts.exclude_from } else { &opts.files_from };
                if let Some(path) = files.last() {
                    if path.len() > NAME_MAX || path.contains(&0) { return Err(Code::Invalid.into()); }
                    let cap = ctx.limits().vals[I_INPUT_BYTES].saturating_sub(self.used);
                    self.access = Some(VfsAccess::read_all_metered(ctx, path, cap)?);
                    continue;
                }
            }
            if self.exclude {
                opts.check_sources()?;
                return Ok(None);
            }
            self.exclude = true;
        }
    }
}
