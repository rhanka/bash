//! Read one immutable, already decompressed archive. The frame checks
//! should_yield between polls and charges spent fuel even on terminal errors.
//! Drop the cursor to cancel. Never hold a source borrow across suspension.
use super::tar_header::{self as wire, Extensions, Header, BLOCK, END};
use super::tar_args::{Operation, Options, Selection};
use crate::mem::{Budget, KBytes, MemError};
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
    stripped: Option<KBytes>,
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
    listing: bool,
    stream: bool,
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
            start: 0, pos: 0, listing: false, stream: false, overrides: Extensions::default(), extension: None,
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
            // Only a listing treats the name as display data. Splicing and
            // filesystem extraction require a relative path before selection.
            if self.stream && h.name.starts_with(b"/") {
                h.name.remove(0);
            }
            if h.name.is_empty() || (!self.listing && !relative(&h.name)) || !match h.kind {
                b'0' | b'5' => true,
                b'1' | b'2' => relative(&h.link),
                _ => false,
            } {
                return Err(INVALID);
            }
            let record = self.start..self.pos;
            self.start = self.pos;
            return Ok(Step::Member(Member {
                header: h, data, record, stripped: None,
                uid: owner(&block[108..116]), gid: owner(&block[116..124]),
            }));
        }
        Ok(Step::Yield)
    }
}

impl From<MemError> for Error {
    fn from(e: MemError) -> Self { wire::Error::Memory(e).into() }
}

impl Member {
    pub fn name(&self) -> &[u8] {
        self.stripped.as_deref().unwrap_or(&self.header.name)
    }

    // Names are bounded by A6's NAME_MAX. With --strip, ignore empty
    // components, including a trailing directory slash.
    fn strip(&mut self, mut count: u64) -> Result<bool, Error> {
        if count == 0 { return Ok(true); }
        let path = &self.header.name;
        let mut out = KBytes::new_in(path.budget());
        for part in path.split(|&c| c == b'/').filter(|p| !p.is_empty()) {
            if count > 0 {
                count -= 1;
                continue;
            }
            if !out.is_empty() { out.try_push(b'/')?; }
            out.try_extend_from_slice(part)?;
        }
        if out.is_empty() { return Ok(false); }
        self.stripped = Some(out);
        Ok(true)
    }
}

/// A8 and A13 keep this state while reading with a fixed set of options.
pub struct Reader {
    cursor: Cursor,
    pending: Option<Member>,
    selection: Selection,
}

impl Reader {
    pub fn new(cursor: Cursor) -> Self { Self { cursor, pending: None, selection: Selection::default() } }

    #[inline(never)]
    pub fn next(&mut self, source: &[u8], opts: &Options, fuel: &mut u64) -> Result<Step, Error> {
        while *fuel != 0 {
            if let Some(member) = self.pending.take() {
                match self.selection.poll(opts, member.name(), fuel) {
                    Some(true) => return Ok(Step::Member(member)),
                    Some(false) => continue,
                    None => {
                        self.pending = Some(member);
                        return Ok(Step::Yield);
                    }
                }
            }
            self.cursor.listing = opts.operation == Some(Operation::List);
            self.cursor.stream = opts.operation == Some(Operation::Extract) && opts.stdout;
            let step = self.cursor.next(source, fuel)?;
            let Step::Member(mut member) = step else { return Ok(step); };
            if member.strip(opts.strip)? {
                self.selection = Selection::default();
                self.pending = Some(member);
            }
        }
        Ok(Step::Yield)
    }
}

impl Member {
    /// Produce a single bounded stdout line. Pass the remaining output cap.
    /// A13 checks should_yield and charges a work unit before each line.
    #[inline(never)]
    pub fn listing(&self, verbose: bool, remaining: u64) -> Result<KBytes, Error> {
        use crate::cmd::support::{fmt_u64, mode_fmt::mode_string};
        use crate::format::{format_strftime, FormatLimitKind};
        use crate::fs::Kind;

        let h = &self.header;
        let budget = h.name.budget();
        let name = self.name();
        let mut length = name.len() + 1;
        let show_link = verbose && h.kind == b'2';
        if show_link { length += 4 + h.link.len(); }
        let (mut u, mut g, mut s) = ([0; 20], [0; 20], [0; 20]);
        let uid = fmt_u64(self.uid.into(), &mut u);
        let gid = fmt_u64(self.gid.into(), &mut g);
        let size = fmt_u64(h.size, &mut s);
        // Mode, owner (left aligned), size (right aligned), UTC timestamp.
        let owner_width = 10.max(uid.len() + 1 + gid.len());
        let size_width = 8.max(size.len());
        if verbose { length += 11 + owner_width + 1 + size_width + 14; }
        if length as u64 > remaining { return Err(Error::Output); }
        let mut out = KBytes::with_capacity_in(length, budget)?;
        if verbose {
            let mut mode = [0; 10];
            let kind = if h.kind == b'5' { Kind::Dir } else { Kind::File };
            mode_string(kind, h.mode, &mut mode);
            out.try_extend_from_slice(&mode)?;
            out.try_push(b' ')?;
            out.try_extend_from_slice(uid)?;
            out.try_push(b'/')?;
            out.try_extend_from_slice(gid)?;
            out.try_resize(12 + owner_width + size_width - size.len(), b' ')?;
            out.try_extend_from_slice(size)?;
            let time = i64::try_from(h.mtime).map_err(|_| INVALID)?;
            let stamp = format_strftime(b" %b %e %H:%M ", time, None, 16, 14, budget, &mut |_| Ok(()))
                .map_err(|e| match e {
                    FormatLimitKind::Mem(m) => Error::from(m),
                    _ => INVALID,
                })?;
            out.try_extend_from_slice(&stamp)?;
        }
        out.try_extend_from_slice(name)?;
        if show_link {
            out.try_extend_from_slice(b" -> ")?;
            out.try_extend_from_slice(&h.link)?;
        }
        out.try_push(b'\n')?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::LimitId;
    use crate::util::bytes_in;

    type Check<T = ()> = Result<T, &'static str>;

    fn budget() -> Check<Budget> {
        Budget::root(LimitId(42), 65536).map_err(|_| "budget")
    }

    fn add(a: &mut KBytes, kind: u8, name: &[u8], data: &[u8]) -> Check {
        let b = a.budget();
        let h = Header {
            name: bytes_in(name, b).map_err(|_| "name")?, kind, size: data.len() as u64,
            mode: 0o751, mtime: 946684800, link: KBytes::new_in(b),
        };
        let block = wire::emit(&h).map_err(|_| "header")?;
        a.try_extend_from_slice(&block).map_err(|_| "block")?;
        a.try_extend_from_slice(data).map_err(|_| "body")?;
        a.try_resize(a.len() + wire::padding(h.size), 0).map_err(|_| "pad")
    }

    fn finish(a: &mut KBytes) -> Check {
        a.try_extend_from_slice(&END).map_err(|_| "end")
    }

    fn read(a: &KBytes, opts: &Options, extract: bool, out: &mut KBytes) -> Check {
        let mut reader = Reader::new(Cursor::new(a.budget(), a.len() as u64, 4096, 16));
        for _ in 0..16384 {
            let mut fuel = 1;
            let step = reader.next(a, opts, &mut fuel).map_err(|_| "read")?;
            if fuel != 0 { return Err("uncharged poll"); }
            match step {
                Step::Yield => continue,
                Step::End(n) => return if n + END.len() == a.len() { Ok(()) } else { Err("end offset") },
                Step::Member(m) if extract => {
                    let data = a.get(m.data).ok_or("range")?;
                    out.try_extend_from_slice(data).map_err(|_| "extract")?;
                }
                Step::Member(m) => {
                    let line = m.listing(opts.verbose, 8192).map_err(|_| "format")?;
                    out.try_extend_from_slice(&line).map_err(|_| "list")?;
                }
            }
        }
        Err("no progress")
    }

    #[test]
    fn oracle_39_tar_read() -> Check {
        let b = budget()?;
        let mut a = KBytes::new_in(&b);
        add(&mut a, b'5', b"d/", b"")?;
        add(&mut a, b'0', b"d/f", b"read")?;
        finish(&mut a)?;
        let mut selected = Options::new(&b, 2);
        selected.names.try_push(bytes_in(b"d/f", &b).map_err(|_| "path")?).map_err(|_| "select")?;
        let mut out = KBytes::new_in(&b);
        let snap = include_str!("../../../../test/cases/l16a1-s20/39-tar-read.snap.json");
        let mut steps = snap.split("\"stdout\": \"").skip(1);
        for first in [true, false] {
            out.clear();
            if first {
                read(&a, &selected, true, &mut out)?;
                read(&a, &Options::new(&b, 2), false, &mut out)?;
            } else {
                read(&a, &selected, false, &mut out)?;
            }
            let expected = steps.next().and_then(|s| s.split_once('"')).ok_or("stdout")?.0;
            if !out.split(|&c| c == b'\n').eq(expected.split("\\n").map(str::as_bytes)) {
                return Err("39-tar-read stdout");
            }
        }
        Ok(())
    }

    #[test]
    fn stripped_selection_and_verbose_listing() -> Check {
        let b = budget()?;
        let mut a = KBytes::new_in(&b);
        add(&mut a, b'5', b"d/", b"")?;
        add(&mut a, b'5', b"d/n/", b"")?;
        add(&mut a, b'0', b"d//n//f", b"read")?;
        add(&mut a, b'0', b"d/n/g", b"g")?;
        finish(&mut a)?;
        let mut opts = Options::new(&b, 8);
        opts.strip = 1;
        opts.verbose = true;
        opts.names.try_push(bytes_in(b"n", &b).map_err(|_| "name")?).map_err(|_| "include")?;
        opts.excludes.try_push(bytes_in(b"g", &b).map_err(|_| "g")?).map_err(|_| "exclude")?;
        let mut out = KBytes::new_in(&b);
        read(&a, &opts, false, &mut out)?;
        if out.as_slice() != b"drwxr-x--x 0/0               0 Jan  1 00:00 n\n-rwxr-x--x 0/0               4 Jan  1 00:00 n/f\n" {
            return Err("verbose lines");
        }
        opts.names.clear();
        opts.wildcards = true;
        opts.names.try_push(bytes_in(b"*f", &b).map_err(|_| "pattern")?).map_err(|_| "glob")?;
        out.clear();
        read(&a, &opts, true, &mut out)?;
        if out.as_slice() != b"read" { return Err("wildcard"); }
        opts.strip = u64::MAX;
        out.clear();
        read(&a, &opts, false, &mut out)?;
        if !out.is_empty() { return Err("overstrip"); }
        Ok(())
    }

    #[test]
    fn caps_and_truncations() -> Check {
        let b = budget()?;
        let mut a = KBytes::new_in(&b);
        add(&mut a, b'0', b"f", b"\0")?;
        finish(&mut a)?;
        let cursor = || Cursor::new(&b, 2048, 1, 1);
        let mut c = cursor();
        let Ok(Step::Member(m)) = c.next(&a, &mut 1) else { return Err("exact limits"); };
        if m.data != (512..513) || m.record != (0..1024)
            || !matches!(c.next(&a, &mut 1), Ok(Step::End(1024)))
            || !matches!(m.listing(false, 2), Ok(line) if line.as_slice() == b"f\n")
            || !matches!(m.listing(false, 1), Err(Error::Output))
            || !matches!(m.listing(true, 46), Ok(line) if line.len() == 46)
            || !matches!(m.listing(true, 45), Err(Error::Output))
        {
            return Err("range, end or output cap");
        }
        for (archive, entry, count, error) in [
            (2047, 1, 1, wire::Error::ArchiveLimit.into()),
            (2048, 0, 1, wire::Error::EntryLimit.into()),
            (2048, 1, 0, Error::Entries),
        ] {
            if Cursor::new(&b, archive, entry, count).next(&a, &mut 1).err() != Some(error) {
                return Err("cap exceeded");
            }
        }
        for n in 0..a.len() {
            let mut c = cursor();
            let source = a.get(..n).ok_or("short slice")?;
            let mut step = c.next(source, &mut 1);
            if n >= 1024 && matches!(step, Ok(Step::Member(_))) {
                step = c.next(source, &mut 1);
            }
            if step.err() != Some(INVALID) { return Err("truncated archive"); }
        }
        if !matches!(cursor().next(&END, &mut 1), Ok(Step::End(0))) { return Err("empty"); }
        *a.last_mut().ok_or("end byte")? = 1;
        if c.next(&a, &mut 1).err() != Some(INVALID) { return Err("bad second end block"); }
        *a.first_mut().ok_or("first byte")? ^= 1;
        if cursor().next(&a, &mut 1).err() != Some(INVALID) { return Err("checksum"); }
        Ok(())
    }

    #[test]
    fn extensions_resume_cancel_and_count() -> Check {
        let b = budget()?;
        let mut a = KBytes::new_in(&b);
        add(&mut a, b'x', b"pax", b"12 path=abc\n10 size=2\n")?;
        add(&mut a, b'0', b"raw", b"x\0z")?;
        add(&mut a, b'L', b"long", b"abc\0")?;
        add(&mut a, b'0', b"raw", b"Y")?;
        finish(&mut a)?;
        let cursor = |count| Cursor::new(&b, a.len() as u64, 22, count);
        let used = b.used();
        let mut c = cursor(4);
        if !matches!(c.next(&a, &mut 0), Ok(Step::Yield)) || b.used() != used
            || !matches!(c.next(&a, &mut 2), Ok(Step::Yield)) || b.used() == used
        {
            return Err("extension suspension");
        }
        drop(c);
        if b.used() != used { return Err("cancel"); }
        let mut c = cursor(3);
        let Ok(Step::Member(m)) = c.next(&a, &mut 4) else { return Err("PAX"); };
        if m.name() != b"abc" || m.header.size != 2 || m.record != (0..2048)
            || a.get(m.data) != Some(b"x\0".as_slice())
            || c.next(&a, &mut 3).err() != Some(Error::Entries)
        {
            return Err("effective size, extension span or count");
        }
        let mut out = KBytes::new_in(&b);
        read(&a, &Options::new(&b, 4), true, &mut out)?;
        if out.as_slice() != b"x\0Y" { return Err("duplicate extraction"); }
        out.clear();
        read(&a, &Options::new(&b, 4), false, &mut out)?;
        if out.as_slice() != b"abc\nabc\n" { return Err("duplicate list"); }
        Ok(())
    }

    #[test]
    fn reject_before_strip_or_selection() -> Check {
        let b = budget()?;
        let mut a = KBytes::new_in(&b);
        let mut opts = Options::new(&b, 1);
        opts.strip = 2;
        for (kind, name) in [
            (b'0', b"../a".as_slice()), (b'0', b"/a"), (b'0', b"C:/a"), (b'0', b"a\\b"),
            (b'3', b"device"), (b'L', b"orphan"),
        ] {
            a.clear();
            add(&mut a, kind, name, b"x")?;
            finish(&mut a)?;
            let mut reader = Reader::new(Cursor::new(&b, 2048, 1, 1));
            if reader.next(&a, &opts, &mut 4).err() != Some(INVALID) { return Err("invalid member"); }
        }
        Ok(())
    }

    #[test]
    fn check_effective_headers_before_payload_access() -> Check {
        let b = budget()?;
        let mut a = KBytes::new_in(&b);
        for (kind, data, member, error) in [
            (b'x', b"12 size=999\n".as_slice(), b'0', wire::Error::EntryLimit.into()),
            (b'K', b"../out\0", b'2', INVALID),
            (b'L', b"/out\0", b'0', INVALID),
            (b'x', b"12 path=..x", b'0', INVALID),
        ] {
            a.clear();
            add(&mut a, kind, b"ext", data)?;
            add(&mut a, member, b"file", b"")?;
            finish(&mut a)?;
            let mut c = Cursor::new(&b, 2560, 12, 2);
            if c.next(&a, &mut 3).err() != Some(error) { return Err("override validation"); }
        }
        a.clear();
        let mut deep = [b'/'; wire::NAME_MAX];
        for byte in deep.iter_mut().step_by(2) { *byte = b'x'; }
        add(&mut a, b'L', b"long", &deep)?;
        add(&mut a, b'5', b"dir", b"")?;
        finish(&mut a)?;
        let mut opts = Options::new(&b, 2);
        opts.strip = 2047;
        let mut out = KBytes::new_in(&b);
        read(&a, &opts, false, &mut out)?;
        if out.as_slice() != b"x\n" { return Err("deep name"); }
        Ok(())
    }
}
