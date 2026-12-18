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
    NameLimit,
    RecordLimit,
    NeedsPax,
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

// Reject embedded NULs with nonzero tails, including in GNU overrides.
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

// Both conventions count the checksum field as eight spaces. Legacy
// writers summed signed bytes. Emit only the standard unsigned sum.
fn checksums(block: &[u8; BLOCK]) -> (u64, i32) {
    block[..148].iter().chain(&block[156..])
        .fold((8 * 32, 8 * 32), |(unsigned, signed), &b| {
            (unsigned + u64::from(b), signed + i32::from(b as i8))
        })
}

/// Decode exactly one block. None denotes a zero block. The cursor checks
/// archive magic and both end blocks. Member paths still require destination validation.
pub fn parse(block: &[u8], budget: &Budget) -> Result<Option<Header>, Error> {
    let b: &[u8; BLOCK] = block.try_into().map_err(|_| Invalid)?;
    if b.iter().all(|&v| v == 0) { return Ok(None); }
    let stored = octal(&b[148..156])?;
    let (unsigned, signed) = checksums(b);
    if stored == 0 || (stored != unsigned && u64::try_from(signed) != Ok(stored)) {
        return Err(Invalid);
    }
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
// directory names ending in '/'. Never normalize a potentially escaping path.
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
    let (sum, _) = checksums(&b);
    put_octal(sum, &mut b[148..154])?;
    b[155] = b' ';
    Ok(b)
}

/// Emit a standalone ustar header. Never silently truncate names.
pub fn emit(h: &Header) -> Result<[u8; BLOCK], Error> {
    check_name(&h.name)?;
    if !h.link.is_empty() { check_name(&h.link)?; }
    let (prefix, name) = split(&h.name).ok_or(NeedsPax)?;
    if h.link.len() > 100 { return Err(NeedsPax); }
    write_block(h, prefix, name, &h.link)
}

// Bound a single poll, including unknown keys. The cursor enforces the
// archive's cumulative limits separately for every extension member.
pub const NAME_MAX: usize = 4096;
const RECORD_MAX: usize = NAME_MAX + 64;

fn check_name(name: &[u8]) -> Result<(), Error> {
    if name.len() > NAME_MAX { return Err(NameLimit); }
    if name.is_empty() || name.contains(&0) { return Err(Invalid); }
    Ok(())
}

#[derive(Default)]
pub struct Extensions {
    pos: usize,
    name: Option<KBytes>,
    link: Option<KBytes>,
    size: Option<u64>,
    mtime: Option<u64>,
    global_mtime: Option<u64>,
}

fn decimal(bytes: &[u8]) -> Result<u64, Error> {
    crate::util::parse_u64(bytes).ok_or(Invalid)
}

impl Extensions {
    /// Feed the same unpadded extension payload until true. A poll handles
    /// at most one record. Errors are terminal. Drop the state to cancel.
    pub fn poll(&mut self, kind: u8, data: &[u8], budget: &Budget, fuel: &mut u64) -> Result<bool, Error> {
        if *fuel == 0 { return Ok(false); }
        *fuel -= 1;
        if matches!(kind, b'L' | b'K') {
            if data.len() > NAME_MAX + 1 { return Err(NameLimit); }
            let name = field(data)?;
            check_name(name)?;
            let slot = if kind == b'L' { &mut self.name } else { &mut self.link };
            *slot = Some(bytes_in(name, budget)?);
            return Ok(true);
        }
        if !matches!(kind, b'x' | b'g') { return Err(Invalid); }
        let rest = data.get(self.pos..).ok_or(Invalid)?;
        let space = rest.iter().take(21).position(|&b| b == b' ').ok_or(Invalid)?;
        let len = decimal(&rest[..space])?;
        if len > RECORD_MAX as u64 { return Err(RecordLimit); }
        let record = rest.get(space + 1..len as usize).and_then(|s| s.strip_suffix(b"\n")).ok_or(Invalid)?;
        let eq = record.iter().position(|&b| b == b'=').ok_or(Invalid)?;
        let key = &record[..eq];
        if key.is_empty() || key.iter().any(|&b| b <= b' ') { return Err(Invalid); }
        let value = &record[eq + 1..];
        match key {
            b"path" | b"linkpath" | b"size" if kind == b'g' => return Err(Invalid),
            b"path" | b"linkpath" => {
                check_name(value)?;
                let slot = if key == b"path" { &mut self.name } else { &mut self.link };
                *slot = Some(bytes_in(value, budget)?);
            }
            b"size" => self.size = Some(decimal(value)?),
            b"mtime" if value.is_empty() && kind == b'g' => self.global_mtime = None,
            b"mtime" => {
                let mut parts = value.splitn(2, |&b| b == b'.');
                let time = decimal(parts.next().ok_or(Invalid)?)?;
                if let Some(frac) = parts.next() {
                    if frac.is_empty() || !frac.iter().all(u8::is_ascii_digit) { return Err(Invalid); }
                }
                if kind == b'g' { self.global_mtime = Some(time); } else { self.mtime = Some(time); }
            }
            _ => {}
        }
        self.pos += len as usize;
        if self.pos != data.len() { return Ok(false); }
        self.pos = 0;
        Ok(true)
    }

    /// Only apply to a real member, before checking its size and target.
    pub fn apply(&mut self, header: &mut Header) -> Result<(), Error> {
        if self.pos != 0 { return Err(Invalid); }
        if let Some(name) = self.name.take() { header.name = name; }
        if let Some(link) = self.link.take() { header.link = link; }
        if let Some(size) = self.size.take() { header.size = size; }
        if let Some(time) = self.mtime.take().or(self.global_mtime) { header.mtime = time; }
        Ok(())
    }
}

// A PAX length includes the digits of the length itself. Both key and
// value are bounded, so at most one extra digit can be needed.
fn record_len(key: &[u8], value: &[u8]) -> usize {
    let base = key.len() + value.len() + 3;
    let digits = |n: usize| crate::cmd::support::fmt_u64(n as u64, &mut [0; 20]).len();
    base + digits(base + digits(base))
}

/// After NeedsPax, emit the extension, its padding and the member header.
/// Work is bounded by two NAME_MAX fields. The caller checks the real
/// member's size separately and accounts for both entries.
pub fn emit_extended(h: &Header, entry_cap: u64, remaining: u64) -> Result<KBytes, Error> {
    check_name(&h.name)?;
    if !h.link.is_empty() { check_name(&h.link)?; }
    let name_parts = split(&h.name);
    let long_link = h.link.len() > 100;
    let fields = [
        (b"path".as_slice(), h.name.as_slice(), name_parts.is_none()),
        (b"linkpath".as_slice(), h.link.as_slice(), long_link),
    ];
    let mut size = 0;
    for (key, value, needed) in fields {
        if needed { size += record_len(key, value) as u64; }
    }
    if size == 0 { return Err(Invalid); }
    let end = next_offset(BLOCK, size, entry_cap, remaining)?;
    let total = end.checked_add(BLOCK).ok_or(ArchiveLimit)?;
    if total as u64 > remaining { return Err(ArchiveLimit); }
    let budget = h.name.budget();
    let ext = Header {
        kind: b'x', mode: 0o644, size, mtime: h.mtime,
        name: KBytes::new_in(budget), link: KBytes::new_in(budget),
    };
    let (prefix, name) = name_parts.unwrap_or((b"", b"PaxFile"));
    let link = if long_link { &[][..] } else { h.link.as_slice() };
    let member = write_block(h, prefix, name, link)?;
    let mut out = KBytes::with_capacity_in(total, budget)?;
    out.try_extend_from_slice(&write_block(&ext, b"", b"PaxHeader", b"")?)?;
    for (key, value, needed) in fields {
        if !needed { continue; }
        let len = record_len(key, value) as u64;
        out.try_extend_from_slice(crate::cmd::support::fmt_u64(len, &mut [0; 20]))?;
        out.try_push(b' ')?;
        out.try_extend_from_slice(key)?;
        out.try_push(b'=')?;
        out.try_extend_from_slice(value)?;
        out.try_push(b'\n')?;
    }
    out.try_resize(end, 0)?;
    out.try_extend_from_slice(&member)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base64::{encode, Base64Limits};
    use crate::mem::LimitId;

    const HEADER: &str = include_str!("../../../../test/cases/l16a1-s6/20-header.snap.json");
    const WALK: &str = include_str!("../../../../test/cases/l16a1-s6/21-walk.snap.json");
    type Check<T = ()> = Result<T, &'static str>;

    fn stdout(snapshot: &str, index: usize) -> Check<&str> {
        let tail = snapshot.split("\"stdout\": \"").nth(index + 1).ok_or("missing observation")?;
        Ok(tail.split_once('"').ok_or("stdout")?.0)
    }

    fn budget() -> Check<Budget> {
        Budget::root(LimitId(42), 65536).map_err(|_| "budget")
    }

    fn sample(b: &Budget, name: &[u8], size: u64) -> Check<Header> {
        Ok(Header {
            name: bytes_in(name, b).map_err(|_| "name")?,
            kind: if name.ends_with(b"/") { b'5' } else { b'0' },
            mode: 0o644, size, mtime: 946684800, link: KBytes::new_in(b),
        })
    }

    fn read(block: &[u8], b: &Budget) -> Check<Header> {
        parse(block, b).map_err(|_| "invalid block")?.ok_or("zero block")
    }

    #[test]
    fn header_oracle() -> Check {
        let b = budget()?;
        let h = sample(&b, b"x", 1)?;
        let block = emit(&h).map_err(|_| "emit x")?;
        let end = next_offset(BLOCK, h.size, 1, 1024).map_err(|_| "offset")?;
        let (count, prefix) = stdout(HEADER, 1)?.split_once(" t\\n").ok_or("count")?;
        if crate::util::parse_u64(count.as_bytes()) != Some((end + END.len()) as u64) {
            return Err("one-byte archive length");
        }
        let limits = Base64Limits { max_output_size: 256, max_string_length: 256, max_array_elements: 2 };
        let encoded = encode(&block[..100], 76, limits, &b, &mut |_| Ok(())).map_err(|_| "base64")?;
        if !encoded.split(|&c| c == b'\n').eq(prefix.split("\\n").map(str::as_bytes))
            || !matches!(parse(b"X", &b), Err(Invalid))
        {
            return Err("20-header name field or invalid archive");
        }
        // Independent fixed-mtime wire observation from the lot's bzip vector.
        let fixed = emit(&sample(&b, b"f", 8)?).map_err(|_| "emit f")?;
        if &fixed[136..157] != b"07033241600\x00007734\0 0" {
            return Err("fixed timestamp, checksum or type");
        }
        Ok(())
    }

    #[test]
    fn walk_oracle() -> Check {
        let b = budget()?;
        let mut archive = KBytes::new_in(&b);
        for (name, body) in [("d/", ""), ("d/a", "A"), ("d/b.txt", "beta"), ("d/n/", ""), ("d/n/i", "I"), ("x", "X")] {
            let h = sample(&b, name.as_bytes(), body.len() as u64)?;
            let block = emit(&h).map_err(|_| "emit walk")?;
            archive.try_extend_from_slice(&block).map_err(|_| "header")?;
            let next = next_offset(archive.len(), h.size, 4, 5120).map_err(|_| "write offset")?;
            archive.try_extend_from_slice(body.as_bytes()).map_err(|_| "body")?;
            archive.try_resize(next, 0).map_err(|_| "padding")?;
        }
        archive.try_extend_from_slice(&END).map_err(|_| "terminator")?;
        let mut off = 0;
        let mut names = core::array::from_fn::<_, 4, _>(|_| KBytes::new_in(&b));
        let mut count = 0;
        while off < archive.len() {
            let block = archive.get(off..off + BLOCK).ok_or("short block")?;
            let Some(h) = parse(block, &b).map_err(|_| "walk")? else { break };
            let name = core::str::from_utf8(&h.name).map_err(|_| "name")?;
            let text = name.ends_with(".txt");
            for (out, selected) in names.iter_mut().zip([name.starts_with("d/"), name == "nope", text, !text]) {
                if selected {
                    out.try_extend_from_slice(&h.name).map_err(|_| "listing")?;
                    out.try_extend_from_slice(b"\\n").map_err(|_| "newline")?;
                }
            }
            let start = off + BLOCK;
            let body = archive.get(start..start + h.size as usize).ok_or("data")?;
            if (name == "d/a" && body != stdout(HEADER, 4)?.as_bytes()) || (h.kind == b'5') != name.ends_with('/') {
                return Err("member contents or directory type");
            }
            count += 1;
            off = next_offset(start, h.size, 4, 5120).map_err(|_| "read offset")?;
        }
        for (i, name) in names.iter().enumerate() {
            if name.as_slice() != stdout(WALK, i)?.as_bytes() { return Err("21-walk order"); }
        }
        if names[0].as_slice() != stdout(HEADER, 0)?.as_bytes() || archive.get(off..) != Some(END.as_slice())
            || stdout(WALK, 4)?.strip_suffix("\\n").and_then(|n| n.parse().ok()) != Some(count)
        {
            return Err("listing, count or terminator");
        }
        Ok(())
    }

    #[test]
    fn ustar_boundaries_and_binary_names() -> Check {
        let b = budget()?;
        let mut path = [0xff; 256];
        path[155] = b'/';
        path[255] = b'/';
        let mut h = sample(&b, &path, 0)?;
        h.link = bytes_in(&[0x80; 100], &b).map_err(|_| "link")?;
        let block = emit(&h).map_err(|_| "full width fields")?;
        let decoded = read(&block, &b)?;
        if decoded.name.as_slice() != path || decoded.link.as_slice() != h.link.as_slice()
            || decoded.kind != b'5' || decoded.mode != h.mode || decoded.mtime != h.mtime
            || &block[345..500] != &path[..155] || &block[..100] != &path[156..]
        {
            return Err("ustar prefix or metadata");
        }
        path[155] = b'a';
        path[156] = b'/';
        h.name = bytes_in(&path, &b).map_err(|_| "prefix")?;
        if !matches!(emit(&h), Err(NeedsPax)) { return Err("oversize prefix"); }
        for name in [b"".as_slice(), b"a\0b", b"a\0"] {
            if !matches!(emit(&sample(&b, name, 0)?), Err(Invalid)) { return Err("invalid name"); }
        }
        h = sample(&b, b"z", 1 << 33)?;
        if !matches!(emit(&h), Err(Invalid)) { return Err("overflowing size"); }
        h.size -= 1;
        let block = emit(&h).map_err(|_| "largest size")?;
        if read(&block, &b)?.size != h.size { return Err("size narrowed"); }
        Ok(())
    }

    #[test]
    fn legacy_signed_checksum() -> Check {
        let b = budget()?;
        let name = [0xff; 50];
        let mut block = emit(&sample(&b, &name, 0)?).map_err(|_| "binary header")?;
        // Fixed wire values from the oracle probe. Each 0xff contributes 255 or -1.
        if &block[148..156] != b"040503\0 " || read(&block, &b)?.name.as_slice() != name {
            return Err("unsigned checksum");
        }
        block[148..156].copy_from_slice(b"007503\0 ");
        if read(&block, &b)?.name.as_slice() != name { return Err("signed checksum"); }
        for bad in [b"007504\0 ", b"-07503\0 ", b"        ", b"000000\0 "] {
            block[148..156].copy_from_slice(bad);
            if !matches!(parse(&block, &b), Err(Invalid)) { return Err("bad checksum"); }
        }
        // The rest of the header contributes 3957. Reject zero and the
        // absolute value of a negative signed sum, even with valid octal.
        block[..50].fill(0x80);
        block[148..156].copy_from_slice(b"004613\0 ");
        if !matches!(parse(&block, &b), Err(Invalid)) { return Err("negated sum"); }
        block[30] = 0x8b;
        block[31..50].fill(0);
        block[148..156].copy_from_slice(b"000000\0 ");
        if !matches!(parse(&block, &b), Err(Invalid)) { return Err("zero sum"); }
        Ok(())
    }

    #[test]
    fn truncation_checksum_and_bad_fields() -> Check {
        let b = budget()?;
        let block = emit(&sample(&b, b"a", 0)?).map_err(|_| "valid block")?;
        for n in 0..BLOCK {
            if !matches!(parse(&block[..n], &b), Err(Invalid)) { return Err("short header"); }
            let mut bad = block;
            bad[n] ^= 1;
            if !matches!(parse(&bad, &b), Err(Invalid)) { return Err("one-bit corruption"); }
        }
        for (at, byte) in [(2, b'b'), (100, b'8'), (124, 0), (130, b'-'), (143, b'9'), (160, b'a'), (350, 1)] {
            let mut bad = block;
            bad[at] = byte;
            put_octal(checksums(&bad).0, &mut bad[148..154]).map_err(|_| "checksum")?;
            if !matches!(parse(&bad, &b), Err(Invalid)) { return Err("invalid field with valid checksum"); }
        }
        if !matches!(parse(&[0; BLOCK], &b), Ok(None)) || !matches!(parse(&END, &b), Err(Invalid)) {
            return Err("wrong block size or terminator");
        }
        Ok(())
    }

    #[test]
    fn archive_and_memory_caps() -> Check {
        if next_offset(512, 513, 513, 1536) != Ok(1536)
            || next_offset(512, 513, 512, 1536) != Err(EntryLimit)
            || next_offset(512, 513, 513, 1535) != Err(ArchiveLimit)
            || next_offset(0, u64::MAX, u64::MAX, u64::MAX) != Err(ArchiveLimit)
            || next_offset(usize::MAX, 1, 1, u64::MAX) != Err(ArchiveLimit)
            || [0, 1, 511, 512, 513].map(padding) != [0, 511, 1, 0, 511]
        {
            return Err("offset arithmetic");
        }
        let b = budget()?;
        let mut h = sample(&b, b"a", 0)?;
        h.link = bytes_in(b"b", &b).map_err(|_| "link")?;
        let block = emit(&h).map_err(|_| "ordinary block")?;
        let exact = Budget::root(LimitId(42), 2).map_err(|_| "exact budget")?;
        let short = Budget::root(LimitId(42), 1).map_err(|_| "short budget")?;
        if !matches!(parse(&block, &exact), Ok(Some(_)))
            || !matches!(parse(&block, &short), Err(Memory(MemError::Limit(LimitId(42)))))
            || short.used() != 0
        {
            return Err("header budget or rollback");
        }
        Ok(())
    }

    #[test]
    fn extended_emission_and_single_unit_resumption() -> Check {
        let b = budget()?;
        let mut h = sample(&b, &[b'a'; NAME_MAX], 0)?;
        h.link = bytes_in(&[b'l'; 101], &b).map_err(|_| "link")?;
        h.kind = b'2';
        let used = b.used();
        if !matches!(emit(&h), Err(NeedsPax))
            || !matches!(emit_extended(&h, 4221, 5632), Err(EntryLimit))
            || !matches!(emit_extended(&h, 4222, 5631), Err(ArchiveLimit))
            || b.used() != used
        {
            return Err("PAX preflight");
        }
        let bytes = emit_extended(&h, 4222, 5632).map_err(|_| "PAX emit")?;
        let ext = read(bytes.get(..BLOCK).ok_or("extension block")?, &b)?;
        let data = bytes.get(BLOCK..4734).ok_or("PAX payload")?;
        let pad = bytes.get(4734..5120).ok_or("PAX padding")?;
        if ext.kind != b'x' || ext.size != 4222 || bytes.len() != 5632
            || !data.starts_with(b"4107 path=") || !data[4107..].starts_with(b"115 linkpath=")
            || pad.iter().any(|&v| v != 0)
        {
            return Err("PAX framing");
        }
        let mut member = read(bytes.get(5120..).ok_or("member")?, &b)?;
        let mut state = Extensions::default();
        let mut fuel = 0;
        if state.poll(b'x', data, &b, &mut fuel) != Ok(false) { return Err("zero fuel advanced"); }
        fuel = 1;
        if state.poll(b'x', data, &b, &mut fuel) != Ok(false) || fuel != 0
            || state.apply(&mut member) != Err(Invalid)
        {
            return Err("partial payload applied");
        }
        fuel = 1;
        if state.poll(b'x', data, &b, &mut fuel) != Ok(true) || fuel != 0
            || state.apply(&mut member).is_err() || member.name.as_slice() != h.name.as_slice()
            || member.link.as_slice() != h.link.as_slice()
        {
            return Err("long name or link lost on resume");
        }
        let mut next = sample(&b, b"next", 0)?;
        if state.apply(&mut next).is_err() || next.name.as_slice() != b"next" || !next.link.is_empty() {
            return Err("override leaked to next member");
        }
        Ok(())
    }

    #[test]
    fn extension_limits_and_cancellation() -> Check {
        let b = budget()?;
        let mut state = Extensions::default();
        let mut fuel = 100;
        for data in [
            b"".as_slice(), b"0 ", b"2 \n", b"12 path=bad", b"12 path=bad!",
            b"12 path=a\0b\n", b"10 size=-\n", b"13 mtime=2.x\n", b"10 hole:z\n",
            b"18446744073709551616 ", b"29 size=18446744073709551616\n",
        ] {
            if state.poll(b'x', data, &b, &mut fuel) != Err(Invalid) { return Err("invalid PAX accepted"); }
        }
        let mut record = [b'a'; RECORD_MAX + 1];
        record[..7].copy_from_slice(b"4160 k=");
        record[RECORD_MAX - 1] = b'\n';
        if state.poll(b'x', &record[..RECORD_MAX], &b, &mut fuel) != Ok(true)
            || state.poll(b'x', b"4161 k=", &b, &mut fuel) != Err(RecordLimit)
            || state.poll(b'L', &[1; NAME_MAX + 1], &b, &mut fuel) != Err(NameLimit)
            || state.poll(b'K', b"a\0b", &b, &mut fuel) != Err(Invalid)
            || state.poll(b'x', b"12 path=abc\n10 size=7\n", &b, &mut fuel) != Ok(false)
            || b.used() != 3
        {
            return Err("extension boundary");
        }
        drop(state);
        if b.used() != 0 { return Err("cancelled extension retained memory"); }
        Ok(())
    }

    #[test]
    fn gnu_overrides_and_pax_scope() -> Check {
        let b = budget()?;
        let mut state = Extensions::default();
        let mut fuel = 5;
        let local = b"10 size=7\n13 mtime=6.7\n";
        for (kind, data, done) in [
            (b'g', b"11 mtime=5\n".as_slice(), true),
            (b'L', b"path\0", true), (b'K', b"target\0", true),
            (b'x', local, false), (b'x', local, true),
        ] {
            if state.poll(kind, data, &b, &mut fuel) != Ok(done) { return Err("override poll"); }
        }
        let mut first = sample(&b, b"one", 0)?;
        let mut second = sample(&b, b"two", 0)?;
        if fuel != 0 || state.apply(&mut first).is_err() || state.apply(&mut second).is_err()
            || first.name.as_slice() != b"path" || first.link.as_slice() != b"target"
            || first.size != 7 || first.mtime != 6 || second.size != 0 || second.mtime != 5
        {
            return Err("local or global override scope");
        }
        Ok(())
    }
}
