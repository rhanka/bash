//! Tar codec selection and append/update before publication by the command frame.
use super::tar_args::{Compression, Operation, Options};
use super::tar_header as wire;
use super::tar_list::{self, Cursor, Step};
use crate::fiber::BYTE_CHUNK;
use crate::mem::{Budget, KBytes, KMap, KVec, MemError};
use core::ops::Range;

#[derive(PartialEq, Eq)]
pub enum Error {
    /// The caller prints "tar: ", the original operand and MISSING.
    Missing,
    Usage(&'static str),
    CompressedLimit,
    Archive(tar_list::Error),
}

impl From<tar_list::Error> for Error {
    fn from(e: tar_list::Error) -> Self { Self::Archive(e) }
}

impl From<MemError> for Error {
    fn from(e: MemError) -> Self { tar_list::Error::from(e).into() }
}

pub const MISSING: &str = ": Cannot open: No such file or directory\n";
const COMPRESSED: &str = "tar: Cannot append/update compressed archives - decompress first\n";
const INVALID: Error = Error::Archive(tar_list::Error::Header(wire::Error::Invalid));
const SIZE: Error = Error::Archive(tar_list::Error::Header(wire::Error::ArchiveLimit));

fn suffix(path: &[u8]) -> Compression {
    use Compression::*;
    if path.ends_with(b".gz") || path.ends_with(b".tgz") { Gzip }
    else if path.ends_with(b".bz2") || path.ends_with(b".tbz2") { Bzip2 }
    else if path.ends_with(b".xz") || path.ends_with(b".txz") { Xz }
    else if path.ends_with(b".zst") || path.ends_with(b".tzst") { Zstd }
    else { Plain }
}

fn magic(input: &[u8]) -> Compression {
    use Compression::*;
    match input {
        [0x1f, 0x8b, ..] => Gzip,
        [b'B', b'Z', b'h', ..] => Bzip2,
        [0xfd, b'7', b'z', b'X', b'Z', 0, ..] => Xz,
        [0x28, 0xb5, 0x2f, 0xfd, ..] => Zstd,
        _ => Plain,
    }
}

/// Pass None on create or a missing archive. On read, preflight the full
/// compressed input before allocating a decoder. A13 bounds decoder output
/// by maxArchiveBytes and encoder output by maxArchiveCompressedBytes.
pub fn select(opts: &Options, input: Option<&[u8]>, compressed_cap: u64) -> Result<Compression, Error> {
    use Compression::Plain;
    let mut codec = opts.compression;
    if opts.auto && opts.writing() && codec == Plain {
        if let Some(path) = &opts.archive { codec = suffix(path); }
    }
    if opts.operation != Some(Operation::Create) {
        let source = input.ok_or(Error::Missing)?;
        let detected = magic(source);
        if opts.writing() && (codec != Plain || detected != Plain) {
            return Err(Error::Usage(COMPRESSED));
        }
        if codec == Plain { codec = detected; }
        if codec != Plain && source.len() as u64 > compressed_cap {
            return Err(Error::CompressedLimit);
        }
    }
    if let Some(message) = codec.create_error() { return Err(Error::Usage(message)); }
    Ok(codec)
}

#[derive(Clone, Copy)]
pub struct Limits {
    pub archive: u64,
    pub entry: u64,
    pub entries: u64,
}

impl Limits {
    fn cursor(self, budget: &Budget) -> Cursor {
        Cursor::new(budget, self.archive, self.entry, self.entries)
    }
}

/// Plan the output from two validated streams. Coalesce contiguous retained
/// records so an append needs only one range regardless of archive length.
struct Plan {
    cursor: Cursor,
    limits: Limits,
    replace: Option<KMap<KBytes, ()>>,
    kept: KVec<Range<usize>>,
    added_end: Option<usize>,
    bytes: usize,
    count: u64,
    extensions: bool,
}

impl Plan {
    fn new(budget: &Budget, limits: Limits, update: bool) -> Self {
        Self {
            cursor: limits.cursor(budget), limits,
            replace: update.then(|| KMap::new_in(budget)),
            kept: KVec::new_in(budget), added_end: None,
            bytes: wire::END.len(), count: 0, extensions: false,
        }
    }

    fn include(&mut self, member: tar_list::Member) -> Result<(), Error> {
        let old = self.added_end.is_some();
        if old && self.replace.as_ref().is_some_and(|set| set.contains_key(&member.header.name)) {
            return Ok(());
        }
        if self.count >= self.limits.entries { return Err(tar_list::Error::Entries.into()); }
        self.count += 1;
        let record = member.record;
        self.bytes = self.bytes.checked_add(record.len()).ok_or(SIZE)?;
        if self.bytes as u64 > self.limits.archive { return Err(SIZE); }
        // Cursor counts physical headers on both inputs. If the merged
        // stream has extensions, check its physical count too before release.
        self.extensions |= member.data.start - record.start > wire::BLOCK;
        if !old {
            if let Some(set) = &mut self.replace { set.try_insert(member.header.name, ())?; }
        } else if let Some(last) = self.kept.last_mut().filter(|r| r.end == record.start) {
            last.end = record.end;
        } else {
            self.kept.try_push(record)?;
        }
        Ok(())
    }

    fn scan(&mut self, old: &[u8], added: &[u8], fuel: &mut u64) -> Result<bool, Error> {
        while *fuel != 0 {
            let source = if self.added_end.is_none() { added } else { old };
            match self.cursor.next(source, fuel)? {
                Step::Yield => break,
                Step::Member(m) => self.include(m)?,
                Step::End(n) if self.added_end.is_none() => {
                    self.added_end = Some(n);
                    self.cursor = self.limits.cursor(self.kept.budget());
                }
                Step::End(_) => return Ok(true),
            }
        }
        Ok(false)
    }
}

enum Stage { Scan, Copy, Verify, Done, Failed }

/// Own the two buffers until completion. Cancellation just drops this state.
/// The frame checks should_yield and charges fuel spent even on errors.
pub struct Splice {
    old: KBytes,
    added: KBytes,
    plan: Plan,
    stage: Stage,
    output: KBytes,
    range: usize,
    copied: usize,
}

impl Splice {
    /// Pass A18's finished archive as added. Never create a missing target.
    pub fn new(
        opts: &Options, old: Option<KBytes>, added: KBytes, limits: Limits,
    ) -> Result<Self, Error> {
        let update = match opts.operation {
            Some(Operation::Update) => true,
            Some(Operation::Append) => false,
            _ => return Err(INVALID),
        };
        // A compressed change is rejected before any decode or size check.
        select(opts, old.as_deref(), 0)?;
        let old = old.ok_or(Error::Missing)?;
        let budget = added.budget();
        Ok(Self {
            plan: Plan::new(budget, limits, update),
            output: KBytes::new_in(budget), stage: Stage::Scan,
            old, added, range: 0, copied: 0,
        })
    }

    pub fn poll(&mut self, fuel: &mut u64) -> Result<bool, Error> {
        let allowance = (*fuel).min(64);
        let mut left = allowance;
        let result = self.advance(&mut left);
        *fuel -= allowance - left;
        if result.is_err() { self.stage = Stage::Failed; }
        result
    }

    fn advance(&mut self, fuel: &mut u64) -> Result<bool, Error> {
        loop {
            match self.stage {
                Stage::Done => return Ok(true),
                Stage::Failed => return Err(INVALID),
                _ if *fuel == 0 => return Ok(false),
                Stage::Scan => {
                    if !self.plan.scan(&self.old, &self.added, fuel)? { return Ok(false); }
                    self.output.try_reserve_exact(self.plan.bytes)?;
                    self.stage = Stage::Copy;
                }
                Stage::Copy => {
                    *fuel -= 1;
                    let retained = self.plan.kept.get(self.range);
                    let source = if let Some(r) = retained {
                        self.old.get(r.clone())
                    } else {
                        // Include exactly the first pair of zero blocks.
                        let end = self.plan.added_end.ok_or(INVALID)?;
                        self.added.get(..end + wire::END.len())
                    }.ok_or(INVALID)?;
                    let rest = source.get(self.copied..).ok_or(INVALID)?;
                    let n = rest.len().min(BYTE_CHUNK);
                    self.output.try_extend_from_slice(&rest[..n])?;
                    self.copied += n;
                    if self.copied != source.len() { continue; }
                    if retained.is_some() {
                        self.range += 1;
                        self.copied = 0;
                    } else if self.plan.extensions {
                        self.plan.cursor = self.plan.limits.cursor(self.output.budget());
                        self.stage = Stage::Verify;
                    } else {
                        self.stage = Stage::Done;
                    }
                }
                Stage::Verify => match self.plan.cursor.next(&self.output, fuel)? {
                    Step::Yield => return Ok(false),
                    Step::Member(_) => {}
                    Step::End(_) => self.stage = Stage::Done,
                },
            }
        }
    }

    pub fn into_output(self) -> Option<KBytes> {
        matches!(self.stage, Stage::Done).then_some(self.output)
    }
}
