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
