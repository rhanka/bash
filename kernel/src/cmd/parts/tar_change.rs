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
    if opts.operation == Some(Operation::Create) {
        if opts.auto && codec == Plain {
            if let Some(path) = &opts.archive { codec = suffix(path); }
        }
    } else if opts.writing() {
        // Changes always scan raw tar records, even under a compressed suffix.
        if codec != Plain { return Err(Error::Usage(COMPRESSED)); }
        input.ok_or(Error::Missing)?;
    } else {
        let source = input.ok_or(Error::Missing)?;
        // Only explicit gzip forces its decoder over recognised magic.
        if codec != Compression::Gzip {
            let detected = magic(source);
            if detected != Plain { codec = detected; }
        }
        if codec != Plain && source.len() as u64 > compressed_cap {
            return Err(Error::CompressedLimit);
        }
    }
    if let Some(message) = codec.error(opts.writing()) { return Err(Error::Usage(message)); }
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
    // A false value marks a slash-terminated operand until A18 emits it.
    replace: Option<KMap<KBytes, bool>>,
    operands: KVec<KBytes>,
    kept: KVec<Range<usize>>,
    added_end: Option<usize>,
    bytes: usize,
    count: u64,
    pending: Option<tar_list::Member>,
    extension_pos: usize,
}

impl Plan {
    fn new(budget: &Budget, limits: Limits, update: bool) -> Self {
        Self {
            cursor: limits.cursor(budget), limits,
            replace: update.then(|| KMap::new_in(budget)), operands: KVec::new_in(budget),
            kept: KVec::new_in(budget), added_end: None,
            bytes: wire::END.len(), count: 0, pending: None, extension_pos: 0,
        }
    }

    fn include(&mut self, pos: usize, member: tar_list::Member) -> Result<(), Error> {
        let old = self.added_end.is_some();
        if pos == member.record.start && old
            && self.replace.as_ref().and_then(|set| set.get(&member.header.name)) == Some(&true) {
            return Ok(());
        }
        if self.count >= self.limits.entries { return Err(tar_list::Error::Entries.into()); }
        self.count += 1;
        // A20 groups extension headers with the real member. Count each
        // physical header in the merged stream before queuing this range.
        if pos + wire::BLOCK < member.data.start {
            self.extension_pos = pos;
            self.pending = Some(member);
            return Ok(());
        }
        let record = member.record;
        self.bytes = self.bytes.checked_add(record.len()).ok_or(SIZE)?;
        if self.bytes as u64 > self.limits.archive { return Err(SIZE); }
        if !old {
            if let Some(set) = &mut self.replace {
                // Compare the old wire name with the source spelling. A18 adds
                // a slash to directory headers unless the operand supplied it.
                let mut name = member.header.name;
                if member.header.kind == b'5' && name.ends_with(b"/") && !set.contains_key(&name) {
                    name.pop();
                }
                set.try_insert(name, true)?;
            }
        } else if let Some(last) = self.kept.last_mut().filter(|r| r.end == record.start) {
            last.end = record.end;
        } else {
            self.kept.try_push(record)?;
        }
        Ok(())
    }

    fn scan(&mut self, old: &[u8], added: &[u8], fuel: &mut u64) -> Result<bool, Error> {
        while *fuel != 0 {
            if let Some(name) = self.operands.pop() {
                *fuel -= 1;
                if name.ends_with(b"/") {
                    self.replace.as_mut().ok_or(INVALID)?.try_insert(name, false)?;
                }
                continue;
            }
            let source = if self.added_end.is_none() { added } else { old };
            if let Some(m) = self.pending.take() {
                *fuel -= 1;
                let pos = self.extension_pos;
                let start = pos + wire::BLOCK;
                let block = source.get(pos..start).ok_or(INVALID)?;
                let h = wire::parse(block, self.kept.budget()).map_err(tar_list::Error::from)?
                    .ok_or(INVALID)?;
                let next = wire::next_offset(start, h.size, self.limits.entry, m.data.start as u64)
                    .map_err(tar_list::Error::from)?;
                self.include(next, m)?;
                continue;
            }
            match self.cursor.next(source, fuel)? {
                Step::Yield => break,
                Step::Member(m) => self.include(m.record.start, m)?,
                // Ignore complete blocks after the end pair, never a partial block.
                Step::End(_) if !source.len().is_multiple_of(wire::BLOCK) => return Err(INVALID),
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

enum Stage { Scan, Copy, Done, Failed }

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
    /// Update takes the source names once A18 has finished walking them.
    #[inline(never)]
    pub fn new(
        opts: &mut Options, old: Option<KBytes>, added: KBytes, limits: Limits,
    ) -> Result<Self, Error> {
        let update = match opts.operation {
            Some(Operation::Update) => true,
            Some(Operation::Append) => false,
            _ => return Err(INVALID),
        };
        select(opts, old.as_deref(), 0)?;
        let old = old.ok_or(Error::Missing)?;
        let budget = added.budget();
        let mut plan = Plan::new(budget, limits, update);
        if update { core::mem::swap(&mut plan.operands, &mut opts.names); }
        Ok(Self {
            plan,
            output: KBytes::new_in(budget), stage: Stage::Scan,
            old, added, range: 0, copied: 0,
        })
    }

    #[inline(never)]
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
                    } else {
                        self.stage = Stage::Done;
                    }
                }
            }
        }
    }

    pub fn into_output(self) -> Option<KBytes> {
        matches!(self.stage, Stage::Done).then_some(self.output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tar_args::{Parsed, Parser};
    use crate::mem::LimitId;
    use crate::util::bytes_in;

    type Check<T = ()> = Result<T, &'static str>;
    const CAPS: Limits = Limits { archive: 32768, entry: 4096, entries: 16 };

    fn budget() -> Check<Budget> {
        Budget::root(LimitId(7), 1 << 20).map_err(|_| "budget")
    }

    fn options(b: &Budget, flags: &[u8], path: &[u8]) -> Check<Options> {
        let mut opts = Options::new(b, CAPS.entries);
        let mut args = [
            bytes_in(flags, b).map_err(|_| "flags")?,
            bytes_in(path, b).map_err(|_| "path")?,
            bytes_in(b"x", b).map_err(|_| "name")?,
        ];
        match Parser::default().poll(&mut args, &mut opts, &mut 128) {
            Ok(Parsed::Ready) => Ok(opts),
            _ => Err("parse"),
        }
    }

    fn archive(b: &Budget, files: &[(&[u8], &[u8])]) -> Check<KBytes> {
        let mut out = KBytes::new_in(b);
        for &(name, body) in files {
            let h = wire::Header {
                name: bytes_in(name, b).map_err(|_| "name")?,
                kind: if name.ends_with(b"/") { b'5' } else { b'0' },
                size: body.len() as u64, mode: 0o644, mtime: 1, link: KBytes::new_in(b),
            };
            match wire::emit(&h) {
                Ok(block) => out.try_extend_from_slice(&block),
                Err(wire::Error::NeedsPax) => {
                    let headers = wire::emit_extended(&h, CAPS.entry, CAPS.archive).map_err(|_| "pax")?;
                    out.try_extend_from_slice(&headers)
                }
                _ => return Err("header"),
            }.map_err(|_| "headers")?;
            out.try_extend_from_slice(body).map_err(|_| "data")?;
            out.try_resize(out.len() + wire::padding(h.size), 0).map_err(|_| "pad")?;
        }
        out.try_extend_from_slice(&wire::END).map_err(|_| "end")?;
        Ok(out)
    }

    fn run(mut splice: Splice) -> Result<KBytes, Error> {
        if splice.poll(&mut 0)? { return Err(INVALID); }
        for _ in 0..4096 {
            let mut fuel = 1;
            let done = splice.poll(&mut fuel)?;
            if fuel != 0 { return Err(INVALID); }
            if done { return splice.into_output().ok_or(INVALID); }
        }
        Err(INVALID)
    }

    fn observe(a: &KBytes, extract_x: bool) -> Check<KBytes> {
        let mut out = KBytes::new_in(a.budget());
        let mut cursor = CAPS.cursor(a.budget());
        for _ in 0..128 {
            match cursor.next(a, &mut 1).map_err(|_| "cursor")? {
                Step::Yield => continue,
                Step::End(n) if n + wire::END.len() == a.len() => return Ok(out),
                Step::End(_) => return Err("extra padding"),
                Step::Member(m) if !extract_x => {
                    let line = m.listing(false, 4096).map_err(|_| "listing")?;
                    out.try_extend_from_slice(&line).map_err(|_| "line")?;
                }
                Step::Member(m) if m.name() == b"x" => {
                    out.try_extend_from_slice(a.get(m.data).ok_or("range")?).map_err(|_| "x")?;
                }
                Step::Member(_) => {}
            }
        }
        Err("cursor stalled")
    }

    #[test]
    fn oracle_27_append_update_duplicates_and_missing() -> Check {
        let b = budget()?;
        let mut r = options(&b, b"-rf", b"t")?;
        let mut u = options(&b, b"-uf", b"t")?;
        let x = || archive(&b, &[(b"x", b"X")]);
        let mut t = x()?;
        let add = archive(&b, &[(b"d/a", b"A")])?;
        t = run(Splice::new(&mut r, Some(t), add, CAPS).map_err(|_| "r")?).map_err(|_| "append")?;
        if observe(&t, false)?.as_slice() != b"x\nd/a\n" { return Err("order"); }
        t = run(Splice::new(&mut u, Some(t), x()?, CAPS).map_err(|_| "u")?).map_err(|_| "update")?;
        if observe(&t, false)?.as_slice() != b"d/a\nx\n" { return Err("replacement"); }
        t = run(Splice::new(&mut r, Some(t), x()?, CAPS).map_err(|_| "r")?).map_err(|_| "duplicate")?;
        if observe(&t, true)?.as_slice() != b"XX" { return Err("duplicates"); }
        let mut new = options(&b, b"-rf", b"new")?;
        if !matches!(Splice::new(&mut new, None, x()?, CAPS), Err(Error::Missing))
            || select(&options(&b, b"-tf", b"new")?, None, 0) != Err(Error::Missing)
            || MISSING != ": Cannot open: No such file or directory\n"
        { return Err("missing archive"); }
        Ok(())
    }

    #[test]
    fn update_matches_source_names_before_directory_slashes_are_added() -> Check {
        let b = budget()?;
        for (operand, child) in [("d", "d/a"), ("d/", "d//a")] {
            let mut u = options(&b, b"-uf", b"t")?;
            *u.names.first_mut().ok_or("operand")? = bytes_in(operand.as_bytes(), &b).map_err(|_| "name")?;
            let old = archive(&b, &[(b"d/", b""), (b"d/a", b"A")])?;
            let added = archive(&b, &[(b"d/", b""), (child.as_bytes(), b"B")])?;
            let state = Splice::new(&mut u, Some(old), added, CAPS).map_err(|_| "open")?;
            let out = run(state).map_err(|_| "update")?;
            let want = if operand == "d" {
                archive(&b, &[(b"d/", b""), (b"d/", b""), (b"d/a", b"B")])?
            } else {
                archive(&b, &[(b"d/a", b"A"), (b"d/", b""), (b"d//a", b"B")])?
            };
            if out != want { return Err("directory update"); }
        }
        Ok(())
    }

    #[test]
    fn oracle_28_gzip_creation_magic_stdio_and_refusal() -> Check {
        use super::super::deflate::Encoder;
        use crate::inflate::Decoder;

        crate::mem::testing::reset(1 << 30);
        let b = budget()?;
        let d = b"d/\nd/a\nd/b.txt\nd/n/\nd/n/i\n".as_slice();
        let dir = archive(&b, &[
            (b"d/", b""), (b"d/a", b"A"), (b"d/b.txt", b"beta"),
            (b"d/n/", b""), (b"d/n/i", b"I"),
        ])?;
        let x = archive(&b, &[(b"x", b"X")])?;
        for (flags, path, read, plain, want) in [
            ("-czvf", "t.gz", "-tf", &dir, d),
            ("-czf", "-", "-xOzf", &x, b"X"),
            ("-caf", "x.tgz", "-tf", &x, b"x\n"),
        ] {
            let create = options(&b, flags.as_bytes(), path.as_bytes())?;
            if select(&create, None, 4096) != Ok(Compression::Gzip) { return Err("encode codec"); }
            if create.verbose && observe(plain, false)?.as_slice() != d { return Err("verbose"); }
            let mut enc = Encoder::new(&b, 6, 4096).map_err(|_| "encoder")?;
            for _ in 0..200_000 {
                if enc.poll(plain, &mut 1).map_err(|_| "encode")? { break; }
            }
            let gz = enc.into_output().ok_or("unfinished gzip")?;
            let cap = gz.len() as u64;
            let opts = options(&b, read.as_bytes(), path.as_bytes())?;
            if select(&opts, Some(&gz), cap) != Ok(Compression::Gzip)
                || select(&opts, Some(&gz), cap - 1) != Err(Error::CompressedLimit)
            { return Err("decode preflight"); }
            if path == "t.gz" {
                for change in [b"-rzf".as_slice(), b"-uzf"] {
                    let reject = options(&b, change, b"t.gz")?;
                    if select(&reject, Some(&gz), cap) != Err(Error::Usage(
                        "tar: Cannot append/update compressed archives - decompress first\n",
                    )) { return Err("compressed change"); }
                }
            }
            let mut dec = Decoder::new(&b, plain.len() as u64);
            for _ in 0..200_000 {
                if dec.poll(&gz, &mut 1).map_err(|_| "decode")? { break; }
            }
            let out = dec.into_output().ok_or("unfinished decode")?;
            if out != *plain || observe(&out, opts.stdout)?.as_slice() != want {
                return Err("read after creation or refusal");
            }
        }
        Ok(())
    }

    #[test]
    fn changes_ignore_suffix_and_scan_unflagged_compressed_bytes_as_tar() -> Check {
        let b = budget()?;
        let plain = || archive(&b, &[(b"x", b"X")]);
        let add = || archive(&b, &[(b"y", b"Y")]);
        for flag in ["-raf", "-uaf"] {
            let mut opts = options(&b, flag.as_bytes(), b"t.gz")?;
            let state = Splice::new(&mut opts, Some(plain()?), add()?, CAPS).map_err(|_| "auto")?;
            let out = run(state).map_err(|_| "splice")?;
            if observe(&out, false)?.as_slice() != b"x\ny\n" { return Err("suffix"); }
        }
        for flag in ["-rf", "-uf"] {
            let mut opts = options(&b, flag.as_bytes(), b"t")?;
            for prefix in [b"\x1f\x8b".as_slice(), b"BZh9"] {
                let mut input = bytes_in(prefix, &b).map_err(|_| "magic")?;
                input.try_resize(wire::BLOCK, 0).map_err(|_| "block")?;
                let state = Splice::new(&mut opts, Some(input), add()?, CAPS).map_err(|_| "raw")?;
                if run(state).err() != Some(INVALID) { return Err("format"); }
            }
        }
        for flag in ["-rzf", "-ujf", "-rJf"] {
            let mut opts = options(&b, flag.as_bytes(), b"t")?;
            for input in [Some(plain()?), None] {
                if !matches!(Splice::new(&mut opts, input, add()?, CAPS), Err(Error::Usage(COMPRESSED))) {
                    return Err("explicit change");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn read_magic_overrides_all_but_explicit_gzip() -> Check {
        use Compression::*;
        let b = budget()?;
        for (flag, bytes, codec) in [
            ("-tjf", b"\x1f\x8b".as_slice(), Gzip),
            ("-tJf", b"\x1f\x8b", Gzip),
            ("-xJf", b"BZh9", Bzip2),
            ("-tzf", b"BZh9", Gzip),
            ("-tjf", b"plain", Bzip2),
            ("-tzf", b"plain", Gzip),
        ] {
            let opts = options(&b, flag.as_bytes(), b"t")?;
            if select(&opts, Some(bytes), 16) != Ok(codec)
                || select(&opts, Some(bytes), 1) != Err(Error::CompressedLimit)
            { return Err("read precedence"); }
        }
        Ok(())
    }

    #[test]
    fn explicit_suffix_and_magic() -> Check {
        use Compression::*;
        let b = budget()?;
        for (path, prefix, codec) in [
            ("a.gz", b"\x1f\x8b".as_slice(), Gzip),
            ("a.tar.bz2", b"BZh9", Bzip2),
            ("a.tar.xz", b"\xfd7zXZ\0", Xz),
            ("a.tar.zst", b"\x28\xb5\x2f\xfd", Zstd),
            ("a.tar", b"BZ", Plain),
        ] {
            let auto = options(&b, b"-caf", path.as_bytes())?;
            let read = options(&b, b"-tf", b"-")?;
            let want = codec.create_error().map_or(Ok(codec), |e| Err(Error::Usage(e)));
            let reading = codec.error(false).map_or(Ok(codec), |e| Err(Error::Usage(e)));
            if select(&auto, None, 16) != want || select(&read, Some(prefix), 16) != reading {
                return Err("codec");
            }
        }
        for (flag, codec) in [(b"-cJf".as_slice(), Xz), (b"-cjf", Bzip2), (b"-cf", Plain)] {
            let explicit = options(&b, flag, b"t.gz")?;
            let want = codec.create_error().map_or(Ok(codec), |e| Err(Error::Usage(e)));
            if select(&explicit, None, 4096) != want { return Err("explicit"); }
        }
        Ok(())
    }

    #[test]
    fn exact_and_over_limits() -> Check {
        let b = budget()?;
        let mut r = options(&b, b"-rf", b"t")?;
        let exact = Limits { archive: 3072, entry: 2, entries: 2 };
        for (caps, error) in [
            (exact, None),
            (Limits { archive: 3071, ..exact }, Some(SIZE)),
            (Limits { entry: 1, ..exact }, Some(tar_list::Error::Header(wire::Error::EntryLimit).into())),
            (Limits { entries: 1, ..exact }, Some(tar_list::Error::Entries.into())),
        ] {
            let old = archive(&b, &[(b"x", b"\0\xff")])?;
            let added = archive(&b, &[(b"x", b"!")])?;
            let state = Splice::new(&mut r, Some(old), added, caps).map_err(|_| "open")?;
            match (run(state), error) {
                (Ok(a), None) if observe(&a, true)?.as_slice() == b"\0\xff!" => {}
                (Err(got), Some(want)) if got == want => {}
                _ => return Err("cap"),
            }
        }
        Ok(())
    }

    #[test]
    fn extensions_count_and_move_with_their_member() -> Check {
        let b = budget()?;
        let mut r = options(&b, b"-rf", b"t")?;
        let mut u = options(&b, b"-uf", b"t")?;
        let long = &[b'n'; 270][..];
        for count in [5, 6, 4] {
            let op = if count == 4 { &mut u } else { &mut r };
            let old = archive(&b, &[(b"a", b"1"), (long, b"2"), (b"b", b"3")])?;
            let added = archive(&b, &[(long, b"4")])?;
            let caps = Limits { entries: count, ..CAPS };
            let state = Splice::new(op, Some(old), added, caps).map_err(|_| "open")?;
            // Only enough room for parsing. The six-header output cannot fit.
            if count == 5 { b.set_cap(b.used() + 2048); }
            let result = run(state);
            b.set_cap(1 << 20);
            if count == 5 {
                if result.err() != Some(tar_list::Error::Entries.into()) { return Err("pax count"); }
                continue;
            }
            let want = if count == 4 {
                archive(&b, &[(b"a", b"1"), (b"b", b"3"), (long, b"4")])?
            } else {
                archive(&b, &[(b"a", b"1"), (long, b"2"), (b"b", b"3"), (long, b"4")])?
            };
            if result.ok() != Some(want) { return Err("pax splice"); }
        }
        Ok(())
    }

    #[test]
    fn splice_only_discards_block_aligned_trailers() -> Check {
        let b = budget()?;
        for flag in ["-rf", "-uf"] {
            for tail in [b"garbage".as_slice(), &[0xab; wire::BLOCK], &wire::END] {
                let mut opts = options(&b, flag.as_bytes(), b"t")?;
                let mut old = archive(&b, &[(b"x", b"X")])?;
                old.try_extend_from_slice(tail).map_err(|_| "trailer")?;
                let added = archive(&b, &[(b"y", b"Y")])?;
                let state = Splice::new(&mut opts, Some(old), added, CAPS).map_err(|_| "open")?;
                let result = run(state);
                if tail == b"garbage" {
                    if result.err() != Some(INVALID) { return Err("partial block"); }
                } else if result.ok() != Some(archive(&b, &[(b"x", b"X"), (b"y", b"Y")])?) {
                    return Err("aligned trailer");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn truncation_corruption_and_empty_inputs() -> Check {
        let b = budget()?;
        let mut r = options(&b, b"-rf", b"t")?;
        let x = archive(&b, &[(b"x", b"X")])?;
        let empty = || archive(&b, &[]);
        for n in 0..x.len() {
            let short = bytes_in(&x[..n], &b).map_err(|_| "short")?;
            let state = Splice::new(&mut r, Some(short), empty()?, CAPS).map_err(|_| "open")?;
            if run(state).is_ok() { return Err("truncation"); }
        }
        let mut bad = archive(&b, &[(b"x", b"X")])?;
        *bad.first_mut().ok_or("header")? ^= 1;
        let state = Splice::new(&mut r, Some(empty()?), bad, CAPS).map_err(|_| "open")?;
        if run(state).err() != Some(INVALID) { return Err("checksum"); }
        let state = Splice::new(&mut r, Some(empty()?), empty()?, CAPS).map_err(|_| "open")?;
        if run(state).ok() != Some(empty()?) { return Err("empty"); }
        Ok(())
    }

    #[test]
    fn cancellation_and_memory_refusal_never_publish() -> Check {
        let b = budget()?;
        let before = b.used();
        for stop in [0, 1, 2, 5, 7, 10] {
            let mut u = options(&b, b"-uf", b"t")?;
            let old = archive(&b, &[(b"a", b"A")])?;
            let new = archive(&b, &[(b"x", b"X")])?;
            let mut state = Splice::new(&mut u, Some(old), new, CAPS).map_err(|_| "open")?;
            drop(u);
            if stop == 0 {
                b.set_cap(b.used());
                if !matches!(state.poll(&mut 64), Err(Error::Archive(tar_list::Error::Header(
                    wire::Error::Memory(MemError::Limit(_)),
                )))) { return Err("budget"); }
                b.set_cap(1 << 20);
            } else if state.poll(&mut { stop }) != Ok(false) { return Err("yield"); }
            if state.into_output().is_some() || b.used() != before { return Err("cancellation"); }
        }
        Ok(())
    }
}
