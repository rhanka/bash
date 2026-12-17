use sentropic_bash_kernel::mem;
#[path = "../src/cmd/parts/bwt.rs"]
mod bwt;
#[path = "../src/cmd/parts/bz_bits.rs"]
mod bz_bits;
#[path = "../src/cmd/parts/bz_write.rs"]
mod bz_write;

use bwt::{Error, Inverse, RunDecoder, MAX_BLOCK};
use bz_bits::{mtf_take, BitReader, Crc, Huffman, SymbolMap};
use bz_write::Encoder;
use mem::{Budget, KBytes, LimitId, MemError};

type Check<T = ()> = Result<T, Error>;

fn budget(cap: u64) -> Check<Budget> {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| mem::testing::reset(64 << 20));
    Ok(Budget::root(LimitId(12), cap)?)
}

fn encode(input: &[u8], quantum: u64, cap: usize) -> Check<KBytes> {
    let b = budget(32 << 20)?;
    let mut writer = Encoder::new(&b, input.len(), cap);
    if writer.poll(input, &mut 0)? || b.used() != 0 {
        return Err(Error::Invalid);
    }
    for _ in 0..100_000 {
        let mut fuel = quantum;
        let done = writer.poll(input, &mut fuel)?;
        let spent = quantum - fuel;
        if spent == 0 || spent > 4096 || (!done && spent != quantum.min(4096)) {
            return Err(Error::Invalid);
        }
        if done {
            if !writer.poll(input, &mut 0)? {
                return Err(Error::Invalid);
            }
            let bytes = writer.finish().ok_or(Error::Invalid)?;
            if b.used() != bytes.capacity() as u64 {
                return Err(Error::Invalid);
            }
            return Ok(bytes);
        }
    }
    Err(Error::Limit)
}

#[test]
fn exact_caps_and_terminal_errors() -> Check {
    for input in [&b""[..], b"x", b"aaaa\0\xffbbbbaaaa", b"banana"] {
        let bytes = encode(input, 1, usize::MAX)?;
        if bytes.as_slice() != encode(input, u64::MAX, bytes.len())?.as_slice()
            || !matches!(encode(input, 1, bytes.len() - 1), Err(Error::Limit))
        {
            return Err(Error::Invalid);
        }
    }
    let empty = encode(b"", 1, 14)?;
    if empty.as_slice() != b"BZh9\x17rE8P\x90\0\0\0\0" {
        return Err(Error::Invalid);
    }
    let b = budget(13)?;
    let mut writer = Encoder::new(&b, 0, 14);
    let mut fuel = 1;
    if writer.poll(b"", &mut fuel) != Err(Error::Memory(MemError::Limit(LimitId(12))))
        || fuel != 0
        || writer.poll(b"", &mut 1) != Err(Error::Invalid)
        || writer.finish().is_some()
        || b.used() != 0
    {
        return Err(Error::Invalid);
    }
    let mut exact = Encoder::new(&budget(14)?, 0, 14);
    if !exact.poll(b"", &mut 1)? || exact.finish().as_deref() != Some(empty.as_slice()) {
        return Err(Error::Invalid);
    }
    Ok(())
}

#[test]
fn cancellation_and_wrong_input_length_release_all_stages() -> Check {
    let b = budget(1 << 20)?;
    let input = b"abracadabra";
    let mut reached_end = false;
    for stop in 1..1000 {
        let mut encoder = Encoder::new(&b, input.len(), 512);
        if encoder.poll(input, &mut { stop })? {
            reached_end = true;
            break;
        }
        if encoder.finish().is_some() || b.used() != 0 {
            return Err(Error::Invalid);
        }
    }
    let mut encoder = Encoder::new(&b, input.len(), 512);
    if !reached_end
        || encoder.poll(input, &mut 5)?
        || encoder.poll(b"", &mut 1) != Err(Error::Invalid)
        || encoder.finish().is_some()
        || b.used() != 0
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

// Read the two identical groups independently of the writer's code formula.
// All selectors must be zero and the last group must include EOB.
fn read_lengths(bits: &mut BitReader, count: usize) -> Option<Vec<u8>> {
    let mut lengths = Vec::new();
    let mut width = bits.read(5)? as u8;
    for _ in 0..count {
        while bits.read(1)? == 1 {
            width = if bits.read(1)? == 0 {
                width.checked_add(1)?
            } else {
                width.checked_sub(1)?
            };
        }
        lengths.push(width);
    }
    Some(lengths)
}

fn read_last(bits: &mut BitReader) -> Option<Vec<u8>> {
    let mut storage = [0; 256];
    let list = SymbolMap::read(bits)?.alphabet(&mut storage)?;
    if list.is_empty() || bits.read(3)? != 2 {
        return None;
    }
    let selectors = bits.read(15)? as usize;
    for _ in 0..selectors {
        if bits.read(1)? != 0 {
            return None;
        }
    }
    let lengths = read_lengths(bits, list.len() + 2)?;
    if lengths != read_lengths(bits, list.len() + 2)? {
        return None;
    }
    let table = Huffman::new(&lengths)?;
    let mut last = Vec::new();
    let mut weight = 1;
    for i in 0..selectors * 50 {
        let symbol = table.read(bits)? as usize;
        if symbol == list.len() + 1 {
            return (i / 50 + 1 == selectors).then_some(last);
        }
        if symbol < 2 {
            let end = last.len() + weight * (symbol + 1);
            if end > MAX_BLOCK {
                return None;
            }
            last.resize(end, *list.first()?);
            weight *= 2;
        } else {
            last.push(mtf_take(list, symbol - 1)?);
            weight = 1;
        }
    }
    None
}

fn verify(wire: &[u8], mut expected: &[u8], blocks: usize) -> Check {
    let b = budget(16 << 20)?;
    let mut bits = BitReader::new(wire);
    if bits.read(32) != Some(0x425a6839) {
        return Err(Error::Invalid);
    }
    let mut combined = 0u32;
    for _ in 0..blocks {
        if bits.read(16) != Some(0x3141) || bits.read(32) != Some(0x59265359) {
            return Err(Error::Invalid);
        }
        let crc = bits.read(32).ok_or(Error::Invalid)?;
        if bits.read(1) != Some(0) {
            return Err(Error::Invalid);
        }
        let primary = bits.read(24).ok_or(Error::Invalid)? as usize;
        let last = read_last(&mut bits).ok_or(Error::Invalid)?;
        let mut inv = Inverse::new(&b, last.len(), primary)?;
        let mut fuel = u64::MAX;
        while !inv.poll(&last, &mut fuel)? {}
        let runs = inv.finish().ok_or(Error::Invalid)?;
        let mut rle = RunDecoder::new(&b, runs.len(), expected.len() as u64)?;
        while !rle.poll(&runs, &mut fuel)? {}
        let raw = rle.finish().ok_or(Error::Invalid)?;
        expected = expected
            .strip_prefix(raw.as_slice())
            .ok_or(Error::Invalid)?;
        let mut check = Crc::new();
        for &byte in raw.iter() {
            check.update(byte);
        }
        if check.finish() != crc {
            return Err(Error::Invalid);
        }
        combined = combined.rotate_left(1) ^ crc;
    }
    if !expected.is_empty()
        || bits.read(16) != Some(0x1772)
        || bits.read(32) != Some(0x45385090)
        || bits.read(32) != Some(combined)
        || bits.clone().read(8).is_some()
    {
        return Err(Error::Invalid);
    }
    while let Some(bit) = bits.read(1) {
        if bit != 0 {
            return Err(Error::Invalid);
        }
    }
    Ok(())
}

#[test]
fn binary_alphabets_long_runs_and_group_boundaries() -> Check {
    for n in [0, 1, 2, 3, 4, 48, 49, 50, 51, 99, 100, 254, 255, 256] {
        let input: Vec<u8> = (0..n).map(|x| x as u8).collect();
        verify(&encode(&input, 1, 1024)?, &input, usize::from(n != 0))?;
    }
    for input in [vec![0xff; 8192], b"abc".repeat(4096)] {
        verify(&encode(&input, 127, 4096)?, &input, 1)?;
    }
    Ok(())
}

#[test]
fn split_after_first_rle_and_fold_both_blocks() -> Check {
    // 180000 four-byte runs fill exactly one block after inserting counts.
    let mut raw = [1, 1, 1, 1, 2, 2, 2, 2].repeat(90_000);
    raw.push(3);
    verify(&encode(&raw, u64::MAX, 2048)?, &raw, 2)?;
    // Exercise many selectors, all map bits, and an unaligned second header.
    let mut state = 1u32;
    let mut data = Vec::new();
    for _ in 0..MAX_BLOCK + 1000 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        data.push((state >> 24) as u8);
    }
    verify(&encode(&data, u64::MAX, 2 << 20)?, &data, 2)
}

// Minimal fixture builder for the small ustar entries in cases 31 and 40.
fn octal(mut n: usize, field: &mut [u8]) {
    for digit in field.iter_mut().rev() {
        *digit = b'0' + (n & 7) as u8;
        n >>= 3;
    }
}

fn member(archive: &mut Vec<u8>, name: &str, body: &[u8]) {
    let mut h = [0u8; 512];
    for (to, from) in h.iter_mut().zip(name.bytes()) {
        *to = from;
    }
    octal(0o644, &mut h[100..107]);
    octal(0, &mut h[108..115]);
    octal(0, &mut h[116..123]);
    octal(body.len(), &mut h[124..135]);
    h[136..148].copy_from_slice(b"07033241600\0");
    h[148..156].fill(b' ');
    h[156] = if name.ends_with('/') { b'5' } else { b'0' };
    h[257..262].copy_from_slice(b"ustar");
    h[263..269].copy_from_slice(b"00user");
    h[297..301].copy_from_slice(b"user");
    let sum = h.iter().map(|&x| x as usize).sum();
    octal(sum, &mut h[148..154]);
    h[154] = 0;
    archive.extend_from_slice(&h);
    archive.extend_from_slice(body);
    archive.resize(archive.len().next_multiple_of(512), 0);
}

#[test]
fn fixed_mtime_block_matches_case_40_crc() -> Check {
    let mut tar = Vec::new();
    member(&mut tar, "f", b"fixture\n");
    tar.resize(2048, 0);
    let wire = encode(&tar, 1, 512)?;
    // Decoded from the fixed-mtime base64 stream. Code groups can differ.
    if wire.get(..14) != Some(&b"BZh91AY&SY\x06\xeb\x5e\x37"[..]) {
        return Err(Error::Invalid);
    }
    verify(&wire, &tar, 1)
}

#[test]
fn case_31_verbose_members_extraction_and_single_listing() -> Check {
    let case = include_str!("../../test/cases/l16a1-s12/31-bzip-write.case.json");
    let snap = include_str!("../../test/cases/l16a1-s12/31-bzip-write.snap.json");
    let step = |key: &str| -> Check<&str> {
        Ok(snap
            .split_once(key)
            .ok_or(Error::Invalid)?
            .1
            .split_once('"')
            .ok_or(Error::Invalid)?
            .0)
    };
    let verbose = step("\"stderr\": \"")?;
    let extracted = step("\"stdout\": \"")?;
    let listing = snap
        .rsplit_once("\"stdout\": \"")
        .ok_or(Error::Invalid)?
        .1
        .split_once('"')
        .ok_or(Error::Invalid)?
        .0;
    for names in [verbose, listing] {
        let mut tar = Vec::new();
        for name in names.split_terminator("\\n") {
            let mut body = "";
            if !name.ends_with('/') {
                let key = ["\"/", name, "\":\""].concat();
                body = case
                    .split_once(&key)
                    .ok_or(Error::Invalid)?
                    .1
                    .split_once('"')
                    .ok_or(Error::Invalid)?
                    .0;
            }
            if name == "d/b.txt" && body != extracted {
                return Err(Error::Invalid);
            }
            member(&mut tar, name, body.as_bytes());
        }
        tar.resize(tar.len() + 1024, 0);
        verify(&encode(&tar, 1, 2048)?, &tar, 1)?;
    }
    Ok(())
}
