//! Tar wire format. Callers charge one block per header and validate the
//! effective size after extensions, before reading or allocating member data.
use crate::mem::{Budget, KBytes, MemError};
use crate::util::bytes_in;

pub const BLOCK: usize = 512;
pub const END: [u8; 2 * BLOCK] = [0; 2 * BLOCK];

#[derive(PartialEq, Eq)]
pub enum Error {
    Invalid,
    EntryLimit,
    ArchiveLimit,
    Memory(MemError),
}
use Error::*;

impl From<MemError> for Error {
    fn from(e: MemError) -> Self { Memory(e) }
}

pub struct Header {
    pub name: KBytes,
    pub kind: u8,
    pub size: u64,
    pub mode: u32,
    pub mtime: u64,
    pub link: KBytes,
}

pub fn padding(size: u64) -> usize {
    (size.wrapping_neg() % BLOCK as u64) as usize
}

/// Offset of the following header, including the current member's padding.
/// The cursor must also check this offset against the available source.
pub fn next_offset(start: usize, size: u64, entry_cap: u64, archive_cap: u64) -> Result<usize, Error> {
    if size > entry_cap { return Err(EntryLimit); }
    (start as u64).checked_add(size)
        .and_then(|end| end.checked_add(padding(size) as u64))
        .filter(|&end| end <= archive_cap)
        .and_then(|end| usize::try_from(end).ok())
        .ok_or(ArchiveLimit)
}

fn field(bytes: &[u8]) -> Result<&[u8], Error> {
    let n = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let (value, rest) = bytes.split_at(n);
    if rest.iter().any(|&b| b != 0) { return Err(Invalid); }
    Ok(value)
}

fn octal(bytes: &[u8]) -> Result<u64, Error> {
    let mut value = 0;
    let mut digits = false;
    let mut ended = false;
    for &b in bytes {
        match b {
            b' ' if !digits && !ended => continue,
            b' ' | 0 => ended = true,
            b'0'..=b'7' if !ended => {
                digits = true;
                value = (value << 3) | u64::from(b - b'0');
            }
            _ => return Err(Invalid),
        }
    }
    digits.then_some(value).ok_or(Invalid)
}

fn checksum(block: &[u8; BLOCK]) -> u64 {
    block[..148].iter().chain(&block[156..])
        .fold(8 * 32, |sum, &b| sum + u64::from(b))
}

/// Decode exactly one block. None denotes a zero block. Check both end
/// blocks in the cursor. Member paths still require destination validation.
pub fn parse(block: &[u8], budget: &Budget) -> Result<Option<Header>, Error> {
    let b: &[u8; BLOCK] = block.try_into().map_err(|_| Invalid)?;
    if b.iter().all(|&v| v == 0) { return Ok(None); }
    if checksum(b) != octal(&b[148..156])? { return Err(Invalid); }
    let mode = octal(&b[100..108])? as u32;
    let size = octal(&b[124..136])?;
    let mtime = octal(&b[136..148])?;
    let prefix = if &b[257..263] == b"ustar\0" { field(&b[345..500])? } else { &[] };
    let suffix = field(&b[..100])?;
    if suffix.is_empty() { return Err(Invalid); }
    let link = field(&b[157..257])?;
    let mut name = KBytes::with_capacity_in(prefix.len() + usize::from(!prefix.is_empty()) + suffix.len(), budget)?;
    if !prefix.is_empty() {
        name.try_extend_from_slice(prefix)?;
        name.try_push(b'/')?;
    }
    name.try_extend_from_slice(suffix)?;
    Ok(Some(Header {
        name, kind: if b[156] == 0 { b'0' } else { b[156] },
        size, mode, mtime, link: bytes_in(link, budget)?,
    }))
}

fn put_octal(mut n: u64, bytes: &mut [u8]) -> Result<(), Error> {
    for slot in bytes.iter_mut().rev() {
        *slot = b'0' + (n & 7) as u8;
        n >>= 3;
    }
    if n != 0 { return Err(Invalid); }
    Ok(())
}

// Prefer the rightmost separator that leaves a nonempty suffix, even for
// directory names ending in '/'. Never normalize a potentially unsafe path.
fn split(name: &[u8]) -> Option<(&[u8], &[u8])> {
    if name.len() <= 100 { return Some((&[], name)); }
    if name.len() > 256 { return None; }
    let pos = (name.len() - 101..=155.min(name.len() - 2))
        .rev().find(|&i| i != 0 && name.get(i) == Some(&b'/'))?;
    Some((name.get(..pos)?, name.get(pos + 1..)?))
}

fn write_block(h: &Header, prefix: &[u8], name: &[u8], link: &[u8]) -> Result<[u8; BLOCK], Error> {
    let mut b = [0; BLOCK];
    b.get_mut(..name.len()).ok_or(Invalid)?.copy_from_slice(name);
    put_octal(h.mode.into(), &mut b[100..107])?;
    b[108..115].fill(b'0');
    b[116..123].fill(b'0');
    put_octal(h.size, &mut b[124..135])?;
    put_octal(h.mtime, &mut b[136..147])?;
    b[156] = h.kind;
    b[157..257].get_mut(..link.len()).ok_or(Invalid)?.copy_from_slice(link);
    b[257..269].copy_from_slice(b"ustar\x0000user");
    b[297..301].copy_from_slice(b"user");
    b[345..500].get_mut(..prefix.len()).ok_or(Invalid)?.copy_from_slice(prefix);
    let sum = checksum(&b);
    put_octal(sum, &mut b[148..154])?;
    b[155] = b' ';
    Ok(b)
}

/// Emit a standalone ustar header. Never silently truncate names.
pub fn emit(h: &Header) -> Result<[u8; BLOCK], Error> {
    let (prefix, name) = split(&h.name).ok_or(Invalid)?;
    if name.is_empty() || h.link.len() > 100 || h.name.contains(&0) || h.link.contains(&0) {
        return Err(Invalid);
    }
    write_block(h, prefix, name, &h.link)
}
