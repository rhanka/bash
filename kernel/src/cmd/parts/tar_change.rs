//! Tar codec selection and append/update before publication by the command frame.
use super::tar_args::{Compression, Operation, Options};
use super::tar_header as wire;
use super::tar_list::{self, Cursor, Step};
use crate::mem::MemError;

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
