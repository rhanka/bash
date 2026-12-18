//! Tar arguments and archive-relative filters. The frame owns all VFS operations.
//! Check should_yield between polls and charge consumed fuel even on errors.

use crate::mem::{Budget, KBytes, KVec, MemError};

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
    // Status 2. Stream the three parts in order without copying the offending value.
    Strip(&'static str, KBytes, &'static str),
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
    conflicting_ops: bool,
    conflicting_codecs: bool,
    max_entries: u64,
}

impl Options {
    pub fn new(b: &Budget, max_entries: u64) -> Self {
        Self {
            conflicting_ops: false, conflicting_codecs: false,
            operation: None, compression: Compression::Plain, auto: false,
            verbose: false, stdout: false, keep: false, touch: false,
            preserve: false, wildcards: false, strip: 0, archive: None,
            directory: None, files_from: KVec::new_in(b), exclude_from: KVec::new_in(b),
            names: KVec::new_in(b), excludes: KVec::new_in(b), max_entries,
        }
    }

    pub fn stdio(&self) -> bool {
        self.archive.as_deref().is_none_or(|a| a.is_empty() || a == b"-")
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
                    b'z' | b'j' | b'J' | ZSTD => {
                        let codec = match key {
                            b'z' => Compression::Gzip,
                            b'j' => Compression::Bzip2,
                            b'J' => Compression::Xz,
                            _ => Compression::Zstd,
                        };
                        self.conflicting_codecs |= self.compression != Compression::Plain
                            && self.compression != codec;
                        self.compression = codec;
                    }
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
        self.conflicting_ops |= self.operation.is_some_and(|old| old != op);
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
    pub fn create_error(self) -> Option<&'static str> { self.error(true) }

    pub fn error(self, creating: bool) -> Option<&'static str> {
        macro_rules! message {
            ($detail:literal) => {
                Some(if creating { concat!("tar: error creating archive: ", $detail) }
                    else { concat!("tar: ", $detail) })
            };
        }
        match self {
            Self::Xz => message!("xz compression requires node-liblzma which failed to load. Install liblzma-dev (apt) or xz (brew) and reinstall dependencies.\n"),
            Self::Zstd => message!("zstd compression requires @mongodb-js/zstd which is not installed. Install it with: npm install @mongodb-js/zstd\n"),
            _ => None,
        }
    }
}

impl Options {
    fn value(&mut self, key: u8, word: KBytes) -> Result<(), Error> {
        match key {
            b'f' => self.archive = Some(word),
            b'C' => self.directory = Some(word),
            b'T' | b'X' => {
                let list = if key == b'T' { &mut self.files_from } else { &mut self.exclude_from };
                list.clear();
                if !word.is_empty() { list.try_push(word)?; }
            }
            EXCLUDE => {
                if self.excludes.len() as u64 >= self.max_entries { return Err(Error::Entries); }
                self.excludes.try_push(word)?;
            }
            _ => return self.name(word),
        }
        Ok(())
    }
}

fn takes_value(key: u8) -> bool {
    matches!(key, b'f' | b'C' | b'T' | b'X' | STRIP | EXCLUDE)
}

#[inline(never)]
fn long(name: &[u8]) -> Option<u8> {
    Some(match name {
        b"create" => b'c',
        b"append" => b'r',
        b"update" => b'u',
        b"extract" | b"get" => b'x',
        b"list" => b't',
        b"file" => b'f',
        b"auto-compress" => b'a',
        b"gzip" | b"gunzip" => b'z',
        b"bzip2" => b'j',
        b"xz" => b'J',
        b"zstd" => ZSTD,
        b"verbose" => b'v',
        b"to-stdout" => b'O',
        b"keep-old-files" => b'k',
        b"touch" => b'm',
        b"directory" => b'C',
        b"preserve" | b"preserve-permissions" => b'p',
        b"absolute-names" => b'P',
        b"files-from" => b'T',
        b"exclude-from" => b'X',
        b"strip" | b"strip-components" => STRIP,
        b"exclude" => EXCLUDE,
        b"wildcards" => WILDCARDS,
        _ => return None,
    })
}

pub const HELP: &str = "tar - manipulate tape archives

Usage: tar [options] [file...]

Description:
  Create, extract, or list contents of tar archives.

  One of -c, -r, -u, -x, or -t is required to specify the operation.

Options:
  -c, --create           create a new archive
  -r, --append           append files to the end of an archive
  -u, --update           only append files newer than copy in archive
  -x, --extract          extract files from an archive
  -t, --list             list contents of an archive
  -f, --file=ARCHIVE     use archive file ARCHIVE
  -a, --auto-compress    use archive suffix to determine compression
  -z, --gzip             filter archive through gzip
  -j, --bzip2            filter archive through bzip2
  -J, --xz               filter archive through xz
  --zstd                 filter archive through zstd
  -v, --verbose          verbosely list files processed
  -O, --to-stdout        extract files to standard output
  -k, --keep-old-files   don't replace existing files when extracting
  -m, --touch            don't extract file modified time
  -C, --directory=DIR    change to directory DIR before performing operations
  -p, --preserve         preserve permissions
  -P, --absolute-names   do not strip leading '/' or block '..' paths
  -T, --files-from=FILE  read files to extract/create from FILE
  -X, --exclude-from=FILE read exclude patterns from FILE
  --strip=N              strip N leading path components on extraction
  --exclude=PATTERN      exclude files matching PATTERN
  --wildcards            use wildcards for pattern matching
      --help             display this help and exit

Examples:
  tar -cvf archive.tar file1 file2     Create archive from files
  tar -czvf archive.tar.gz dir/        Create gzip-compressed archive
  tar -cjvf archive.tar.bz2 dir/       Create bzip2-compressed archive
  tar -rf archive.tar newfile.txt      Append file to archive
  tar -uf archive.tar dir/             Update archive with newer files
  tar -xvf archive.tar                 Extract archive
  tar -xvf archive.tar -C /tmp         Extract to /tmp
  tar -tvf archive.tar                 List archive contents
  tar -xzf archive.tar.gz              Extract gzip archive
  tar -xf archive.tar file1.txt        Extract specific file
  tar -xOf archive.tar file.txt        Extract file to stdout
  tar -xf archive.tar --wildcards '*.txt'  Extract matching files
";

struct Value { key: u8, index: usize, start: usize, copied: usize }

#[derive(Default)]
pub struct Parser {
    checked: usize,
    next: usize,
    operands: bool,
    // Traditional keys consume following words while the bundle is still active.
    bundle: Option<(usize, usize, bool)>,
    value: Option<Value>,
    strip: Option<Strip>,
}

// Parse the decimal prefix one character per poll step, including across long runs of zeroes.
struct Strip {
    index: usize,
    pos: usize,
    negative: Option<bool>,
    number: Option<u64>,
}

impl Strip {
    fn step(&mut self, word: &[u8]) -> bool {
        let rest = word.get(self.pos..).unwrap_or_default();
        let Some(&c) = rest.first() else { return false; };
        if self.negative.is_none() {
            if let Some(width) = (1..=3).find(|&n| rest.get(..n).and_then(|b| core::str::from_utf8(b).ok())
                .and_then(|s| s.chars().next()).is_some_and(|ch|
                    (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}')) {
                self.pos += width;
                return true;
            }
            self.negative = Some(c == b'-');
            if matches!(c, b'+' | b'-') { self.pos += 1; return true; }
        }
        if !c.is_ascii_digit() { return false; }
        self.number = Some(self.number.unwrap_or(0).saturating_mul(10).saturating_add((c - b'0') as u64));
        self.pos += 1;
        true
    }
}

pub enum Parsed { Yield, Help, Ready }

impl Parser {
    fn take(&mut self, key: u8, index: usize, start: usize) {
        self.value = Some(Value { key, index, start, copied: 0 });
    }

    fn following(&mut self, key: u8) {
        self.take(key, self.next, 0);
        self.next += 1;
    }

    /// Pass the same argument vector (without argv[0]) on each poll.
    /// Move whole words out and compact attached values in bounded pieces.
    #[inline(never)]
    pub fn poll(&mut self, args: &mut [KBytes], out: &mut Options, fuel: &mut u64)
        -> Result<Parsed, Error>
    {
        while *fuel != 0 {
            *fuel -= 1;
            if let Some(word) = args.get(self.checked) {
                if word.as_slice() == b"--help" { return Ok(Parsed::Help); }
                self.checked += 1;
                continue;
            }
            if let Some(mut strip) = self.strip.take() {
                let word = args.get_mut(strip.index).ok_or(Error::Missing(STRIP))?;
                if strip.step(word) {
                    self.strip = Some(strip);
                    continue;
                }
                let empty = KBytes::new_in(word.budget());
                let value = core::mem::replace(word, empty);
                if let Some(n) = strip.number.filter(|&n| n == 0 || strip.negative != Some(true)) {
                    out.strip = n;
                } else {
                    return Err(Error::Strip("tar: invalid number for --strip: '", value, "'\n"));
                }
                continue;
            }
            if let Some(Value { key, index, start, copied }) = self.value.take() {
                let word = args.get_mut(index).ok_or(Error::Missing(key))?;
                let len = word.len().checked_sub(start).ok_or(Error::Missing(key))?;
                let end = len.min(copied.saturating_add(256));
                let chunk = word.get(start..).and_then(|v| v.get(copied..end))
                    .ok_or(Error::Missing(key))?;
                if chunk.contains(&0) { return Err(Error::Usage("tar: invalid argument\n")); }
                if start != 0 {
                    word.copy_within(start + copied..start + end, copied);
                }
                if end < len {
                    self.value = Some(Value { key, index, start, copied: end });
                    continue;
                }
                word.truncate(len);
                if key == STRIP {
                    self.strip = Some(Strip { index, pos: 0, negative: None, number: None });
                } else {
                    let empty = KBytes::new_in(word.budget());
                    out.value(key, core::mem::replace(word, empty))?;
                }
                continue;
            }
            if let Some((i, offset, traditional)) = self.bundle {
                let exhausted = self.next == args.len();
                let Some(word) = args.get_mut(i) else { return Err(Error::Invalid(i, offset)); };
                let Some(&key) = word.get(offset) else {
                    self.bundle = None;
                    continue;
                };
                self.bundle = Some((i, offset + 1, traditional));
                if key <= EXCLUDE {
                    return Err(Error::Invalid(i, offset));
                } else if self.operands {
                    out.name(crate::util::bytes_in(&[b'-', key], word.budget())?)?;
                } else if key == b'-' {
                    if !traditional {
                        word.clear();
                        word.try_extend_from_slice(b"--")?;
                        return Err(Error::Unknown(i));
                    }
                    self.operands = true;
                } else if takes_value(key) {
                    if !traditional && offset + 1 < word.len() {
                        self.bundle = None;
                        self.take(key, i, offset + 1);
                    } else if traditional && exhausted && offset + 1 < word.len() {
                        // A missing value consumes the next expanded key, e.g. tfv opens "-v".
                        let &next = word.get(offset + 1).ok_or(Error::Missing(key))?;
                        if next == 0 { return Err(Error::Usage("tar: invalid argument\n")); }
                        out.value(key, crate::util::bytes_in(&[b'-', next], word.budget())?)?;
                        self.bundle = Some((i, offset + 2, true));
                    } else {
                        self.following(key);
                    }
                } else {
                    out.flag(key, i, offset)?;
                }
                continue;
            }
            let i = self.next;
            let Some(word) = args.get(i) else {
                if out.operation.is_none() { return Err(Error::Usage(REQUIRED)); }
                if out.conflicting_ops { return Err(Error::Usage(CONFLICT)); }
                if out.conflicting_codecs {
                    return Err(Error::Usage("tar: You may not specify more than one compression option\n"));
                }
                if out.files_from.is_empty() && out.exclude_from.is_empty() { out.check_sources()?; }
                return Ok(Parsed::Ready);
            };
            self.next += 1;
            if self.operands {
                self.take(0, i, 0);
            } else if word.as_slice() == b"-" {
                return Err(Error::Invalid(i, 1));
            } else if word.as_slice() == b"--" {
                self.operands = true;
            } else if let Some(rest) = word.strip_prefix(b"--") {
                let split = rest.iter().take(17).position(|&c| c == b'=');
                let name = split.and_then(|n| rest.get(..n)).unwrap_or(rest);
                let key = long(name).ok_or(Error::Unknown(i))?;
                if key == STRIP && split.is_none() { return Err(Error::Unknown(i)); }
                if takes_value(key) {
                    if let Some(n) = split {
                        self.take(key, i, n + 3);
                    } else if key == EXCLUDE && self.next == args.len() {
                        return Err(Error::Usage("tar: option '--exclude' requires an argument\n"));
                    } else {
                        self.following(key);
                    }
                } else if split.is_some() {
                    return Err(Error::Unknown(i));
                } else {
                    out.flag(key, i, 0)?;
                }
            } else if word.starts_with(b"-") {
                self.bundle = Some((i, 1, false));
            } else if i == 0 {
                self.bundle = Some((i, 0, true));
            } else {
                self.take(0, i, 0);
            }
        }
        Ok(Parsed::Yield)
    }
}

/// Load the final -T file, then the final -X file, before checking sources.
/// A parked list keeps only the current line and the next input offset.
pub struct List {
    exclude: bool,
    offset: u64,
    end: usize,
    line: KBytes,
}

impl List {
    pub fn new(b: &Budget, exclude: bool) -> Self {
        Self { exclude, offset: 0, end: 0, line: KBytes::new_in(b) }
    }

    fn finish_line(&mut self, out: &mut Options) -> Result<(), Error> {
        self.line.truncate(self.end);
        self.end = 0;
        if self.line.is_empty() || self.line.first() == Some(&b'#') {
            self.line.clear();
            return Ok(());
        }
        let empty = KBytes::new_in(self.line.budget());
        let word = core::mem::replace(&mut self.line, empty);
        out.value(if self.exclude { EXCLUDE } else { 0 }, word)
    }

    #[inline(never)]
    pub fn poll(&mut self, input: &crate::mem::KChunks, out: &mut Options, fuel: &mut u64)
        -> Result<bool, Error>
    {
        let mut buf = [0; 256];
        while *fuel != 0 {
            *fuel -= 1;
            let n = input.read_at(self.offset, &mut buf);
            if n == 0 {
                self.finish_line(out)?;
                return Ok(true);
            }
            for &byte in buf.iter().take(n) {
                match byte {
                    b'\n' => self.finish_line(out)?,
                    0 => return Err(Error::Usage("tar: invalid name in list\n")),
                    _ if byte.is_ascii_whitespace() || byte == 11 => {
                        if !self.line.is_empty() { self.line.try_push(byte)?; }
                    }
                    _ => {
                        self.line.try_push(byte)?;
                        self.end = self.line.len();
                    }
                }
                self.offset += 1;
            }
        }
        Ok(false)
    }
}

/// A18 passes each source path before adding a directory slash, pruning rejected
/// directories. On read A20 passes the member after applying --strip.
/// Park within a match, including retries at a star or the basename.
#[derive(Default)]
pub struct Selection {
    scanned: usize,
    basename: usize,
    retry: bool,
    wildcard: bool,
    include: bool,
    index: usize,
    pattern: usize,
    subject: usize,
    star: Option<(usize, usize)>,
    deep: Option<(usize, usize)>,
    cross: Option<(usize, usize)>,
}

impl Selection {
    /// Start with a fresh cursor per member. None means yield. A18 applies
    /// exclusions only, A20 also applies the requested names and directories.
    #[inline(never)]
    pub fn poll(&mut self, opts: &Options, name: &[u8], fuel: &mut u64) -> Option<bool> {
        let trimmed = name.strip_suffix(b"/").unwrap_or(name);
        while *fuel != 0 {
            *fuel -= 1;
            if let Some(&byte) = name.get(self.scanned) {
                self.scanned += 1;
                if byte == 0 { return Some(false); }
                if byte == b'/' && self.scanned < name.len() { self.basename = self.scanned; }
                continue;
            }
            let patterns = if self.include { &opts.names } else { &opts.excludes };
            let Some(pattern) = patterns.get(self.index) else {
                if self.include { return Some(false); }
                if opts.writing() || opts.names.is_empty() { return Some(true); }
                self.include = true;
                self.index = 0;
                continue;
            };
            let pattern = if self.include && opts.stdout && opts.operation == Some(Operation::Extract) {
                pattern.strip_prefix(b"/").unwrap_or(pattern)
            } else { pattern.as_slice() };
            let path = if self.retry && self.include { trimmed } else { name };
            let glob = !self.include || opts.wildcards;
            let token = pattern.get(self.pattern);
            let byte = path.get(self.subject);
            // Exclusions match ancestor prefixes. Only literal includes cascade.
            let boundary = byte == Some(&b'/') && (!self.include || !self.wildcard
                || self.subject == trimmed.len());
            if token.is_none() && (byte.is_none() || boundary) {
                return Some(self.include);
            }
            if glob && token == Some(&b'*') {
                self.wildcard = true;
                self.pattern += 1;
                if pattern.get(self.pattern) == Some(&b'*') {
                    self.pattern += 1;
                    self.deep = Some((self.pattern, self.subject));
                    self.cross = None;
                    self.star = None;
                } else {
                    self.star = Some((self.pattern, self.subject));
                }
                continue;
            }
            if byte.is_some() && (token == byte || (glob && token == Some(&b'?'))) {
                if glob && token == Some(&b'?') {
                    self.wildcard = true;
                    // In *?*, retry the first star so ? can consume a separator.
                    if byte != Some(&b'/') && self.cross.is_none() { self.cross = self.star; }
                }
                self.pattern += 1;
                self.subject += 1;
                continue;
            }
            let can_extend = |&(_, from): &(usize, usize)| path.get(from).is_some_and(|&c| c != b'/');
            if self.star == self.cross { self.cross = None; }
            if let Some((resume, from)) = self.star.take().filter(can_extend)
                .or_else(|| self.cross.take().filter(can_extend)) {
                self.pattern = resume;
                self.subject = from + 1;
                self.star = Some((resume, self.subject));
                continue;
            }
            if let Some((resume, from)) = self.deep {
                if from < path.len() {
                    self.pattern = resume;
                    self.subject = from + 1;
                    self.deep = Some((resume, self.subject));
                    continue;
                }
            }
            self.pattern = 0;
            self.deep = None;
            self.wildcard = false;
            // A directory's raw basename is empty. Wildcard includes additionally
            // try the final component without its trailing slash.
            let directory = trimmed.len() != name.len();
            if glob && !self.retry && (self.basename != 0 || directory) {
                self.retry = true;
                self.subject = if directory && (!self.include || pattern.is_empty()) {
                    name.len()
                } else { self.basename };
            } else {
                self.retry = false;
                self.index += 1;
                self.subject = 0;
            }
        }
        None
    }
}
