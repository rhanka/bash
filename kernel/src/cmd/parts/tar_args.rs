//! Tar arguments and archive-relative filters. The frame owns all VFS operations.
//! Check should_yield between polls and charge consumed fuel even on errors.

use crate::mem::{Budget, KBytes, KVec, MemError};
use crate::util::parse_u64;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operation { Create, Append, Update, Extract, List }

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Compression { Plain, Gzip, Bzip2, Xz, Zstd }

pub enum Error {
    Memory(MemError),
    Entries,
    // Hand the offending argument or suffix to support::unknown_option
    // or support::invalid_bundle_opt (both status 1).
    Unknown(usize),
    Invalid(usize, usize),
    Missing(u8),
    Usage(&'static str),
}

impl From<MemError> for Error {
    fn from(e: MemError) -> Self { Self::Memory(e) }
}

pub const EMPTY: &str = "tar: Cowardly refusing to create an empty archive\n";
const REQUIRED: &str = "tar: You must specify one of -c, -r, -u, -x, or -t\n";
const CONFLICT: &str = "tar: You may not specify more than one of -c, -r, -u, -x, or -t\n";

pub struct Options {
    pub operation: Option<Operation>,
    pub compression: Compression,
    pub auto: bool,
    pub verbose: bool,
    pub stdout: bool,
    pub keep: bool,
    pub touch: bool,
    pub preserve: bool,
    pub wildcards: bool,
    pub strip: u64,
    pub archive: Option<KBytes>,
    pub directory: Option<KBytes>,
    pub files_from: KVec<KBytes>,
    pub exclude_from: KVec<KBytes>,
    pub names: KVec<KBytes>,
    pub excludes: KVec<KBytes>,
    max_entries: u64,
}

impl Options {
    pub fn new(b: &Budget, max_entries: u64) -> Self {
        Self {
            operation: None, compression: Compression::Plain, auto: false,
            verbose: false, stdout: false, keep: false, touch: false,
            preserve: false, wildcards: false, strip: 0, archive: None,
            directory: None, files_from: KVec::new_in(b), exclude_from: KVec::new_in(b),
            names: KVec::new_in(b), excludes: KVec::new_in(b), max_entries,
        }
    }

    pub fn stdio(&self) -> bool {
        self.archive.as_deref().is_none_or(|a| a == b"-")
    }

    pub fn writing(&self) -> bool {
        matches!(self.operation, Some(Operation::Create | Operation::Append | Operation::Update))
    }

    fn name(&mut self, value: KBytes) -> Result<(), Error> {
        if self.names.len() as u64 >= self.max_entries { return Err(Error::Entries); }
        self.names.try_push(value)?;
        Ok(())
    }

    /// Recheck after A18 loads the lists. No bytes have been written yet.
    pub fn check_sources(&self) -> Result<(), Error> {
        if self.operation == Some(Operation::Create) && self.names.is_empty() {
            return Err(Error::Usage(EMPTY));
        }
        Ok(())
    }

    fn flag(&mut self, key: u8, arg: usize, offset: usize) -> Result<(), Error> {
        let op = match key {
            b'c' => Operation::Create,
            b'r' => Operation::Append,
            b'u' => Operation::Update,
            b'x' => Operation::Extract,
            b't' => Operation::List,
            _ => {
                match key {
                    b'a' => self.auto = true,
                    b'z' => self.compression = Compression::Gzip,
                    b'j' => self.compression = Compression::Bzip2,
                    b'J' => self.compression = Compression::Xz,
                    ZSTD => self.compression = Compression::Zstd,
                    b'v' => self.verbose = true,
                    b'O' => self.stdout = true,
                    b'k' => self.keep = true,
                    b'm' => self.touch = true,
                    b'p' => self.preserve = true,
                    WILDCARDS => self.wildcards = true,
                    // -P is accepted but cannot relax A17 containment.
                    b'P' => {}
                    _ => return Err(Error::Invalid(arg, offset)),
                }
                return Ok(());
            }
        };
        if self.operation.is_some_and(|old| old != op) { return Err(Error::Usage(CONFLICT)); }
        self.operation = Some(op);
        Ok(())
    }
}

// Long-only options have no short spelling.
const ZSTD: u8 = 1;
const WILDCARDS: u8 = 2;
const STRIP: u8 = 3;
const EXCLUDE: u8 = 4;

impl Compression {
    /// For A9 after explicit selection or suffix detection.
    pub fn create_error(self) -> Option<&'static str> {
        match self {
            Self::Xz => Some("tar: error creating archive: xz compression requires node-liblzma which failed to load. Install liblzma-dev (apt) or xz (brew) and reinstall dependencies.\n"),
            Self::Zstd => Some("tar: error creating archive: zstd compression requires @mongodb-js/zstd which is not installed. Install it with: npm install @mongodb-js/zstd\n"),
            _ => None,
        }
    }
}
