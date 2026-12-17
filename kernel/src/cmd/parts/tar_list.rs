//! Read one immutable, already decompressed archive. The frame checks
//! should_yield between polls and charges spent fuel even on terminal errors.
//! Drop the cursor to cancel. Never hold a source borrow across suspension.
use super::tar_header::{self as wire, Extensions, Header, BLOCK, END};
use crate::mem::Budget;
use core::ops::Range;

#[derive(PartialEq, Eq)]
pub enum Error {
    Header(wire::Error),
    Entries,
    Output,
}

impl From<wire::Error> for Error {
    fn from(e: wire::Error) -> Self { Self::Header(e) }
}

const INVALID: Error = Error::Header(wire::Error::Invalid);

pub struct Member {
    /// Preserve the full name for the confined extraction writer.
    pub header: Header,
    /// Unpadded payload and complete wire record (including extensions).
    pub data: Range<usize>,
    pub record: Range<usize>,
    uid: u32,
    gid: u32,
}

pub enum Step {
    Yield,
    Member(Member),
    /// Offset of the first end block, for appending.
    End(usize),
}

pub struct Cursor {
    budget: Budget,
    archive_cap: u64,
    entry_cap: u64,
    remaining: u64,
    start: usize,
    pos: usize,
    overrides: Extensions,
    extension: Option<(u8, Range<usize>)>,
}

// A6 validates the header checksum but leaves the two listing fields on wire.
fn owner(field: &[u8]) -> u32 {
    let digits = core::str::from_utf8(field).unwrap_or("").trim_matches([' ', '\0']);
    u32::from_str_radix(digits, 8).unwrap_or(0)
}

fn relative(name: &[u8]) -> bool {
    !name.is_empty() && !name.starts_with(b"/")
        && !name.iter().any(|&c| matches!(c, 0 | b':' | b'\\'))
        && !name.split(|&c| c == b'/').any(|part| part == b"..")
}

impl Cursor {
    pub fn new(budget: &Budget, archive_cap: u64, entry_cap: u64, entries: u64) -> Self {
        Self {
            budget: budget.clone(), archive_cap, entry_cap, remaining: entries,
            start: 0, pos: 0, overrides: Extensions::default(), extension: None,
        }
    }

    /// Charge every physical record, including unselected and extension entries.
    /// A9 consumes all members. Listing and extraction also apply A7 selection.
    pub fn next(&mut self, source: &[u8], fuel: &mut u64) -> Result<Step, Error> {
        if source.len() as u64 > self.archive_cap { return Err(wire::Error::ArchiveLimit.into()); }
        while *fuel != 0 {
            if let Some((kind, range)) = &self.extension {
                let data = source.get(range.clone()).ok_or(INVALID)?;
                if self.overrides.poll(*kind, data, &self.budget, fuel)? {
                    self.extension = None;
                }
                continue;
            }
            *fuel -= 1;
            let rest = source.get(self.pos..).ok_or(INVALID)?;
            let block = rest.get(..BLOCK).ok_or(INVALID)?;
            if block == &END[..BLOCK] {
                if self.start != self.pos || !rest.starts_with(&END) { return Err(INVALID); }
                return Ok(Step::End(self.pos));
            }
            self.remaining = self.remaining.checked_sub(1).ok_or(Error::Entries)?;
            if !matches!(block.get(257..263), Some(b"ustar\0" | b"ustar ")) {
                return Err(INVALID);
            }
            let mut h = wire::parse(block, &self.budget)?.ok_or(INVALID)?;
            let extension = matches!(h.kind, b'x' | b'g' | b'L' | b'K');
            if !extension { self.overrides.apply(&mut h)?; }
            let start = self.pos + BLOCK;
            self.pos = wire::next_offset(start, h.size, self.entry_cap, self.archive_cap)?;
            if self.pos > source.len() { return Err(INVALID); }
            // next_offset proved both additions and the conversion to usize fit.
            let data = start..start + h.size as usize;
            if extension {
                self.extension = Some((h.kind, data));
                continue;
            }
            if !relative(&h.name) || !match h.kind {
                b'0' | b'5' => true,
                b'1' | b'2' => relative(&h.link),
                _ => false,
            } {
                return Err(INVALID);
            }
            let record = self.start..self.pos;
            self.start = self.pos;
            return Ok(Step::Member(Member {
                header: h, data, record, uid: owner(&block[108..116]), gid: owner(&block[116..124]),
            }));
        }
        Ok(Step::Yield)
    }
}
