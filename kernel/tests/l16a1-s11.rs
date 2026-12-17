use sentropic_bash_kernel::{base64, mem};
#[allow(dead_code)]
#[path = "../src/cmd/parts/bwt.rs"]
mod bwt;
#[allow(dead_code)]
#[path = "../src/cmd/parts/bz_bits.rs"]
mod bz_bits;
#[path = "../src/cmd/parts/bz_read.rs"]
mod bz_read;

use bz_read::{Decoder, Error};
use mem::{Budget, KBytes, LimitId, MemError};
use Error::Invalid;

type Check = Result<(), Error>;

fn budget(cap: u64) -> Result<Budget, Error> {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| mem::testing::reset(64 << 20));
    Ok(Budget::root(LimitId(11), cap)?)
}

fn vector() -> Result<KBytes, Error> {
    let snap = include_str!("../../test/cases/l16a1-s11/40-bzip-vector.snap.json");
    let text = snap.split_once("\"stdout\": \"").ok_or(Invalid)?.1;
    let encoded = text.split_once('"').ok_or(Invalid)?.0.replace("\\n", "");
    let limits = base64::Base64Limits {
        max_string_length: 256,
        max_output_size: 256,
        max_array_elements: 256,
    };
    base64::decode(
        encoded.as_bytes(),
        base64::Base64DecodeMode::Strict,
        limits,
        &budget(256)?,
        &mut |_| Ok(()),
    )
    .map_err(|_| Invalid)
}

fn decode(input: &[u8], cap: u64, quantum: u64) -> Result<KBytes, Error> {
    let mut reader = Decoder::new(&budget(8 << 20)?, cap);
    if reader.poll(input, &mut 0)? {
        return Err(Invalid);
    }
    for _ in 0..200_000 {
        let mut fuel = quantum;
        let done = reader.poll(input, &mut fuel);
        if fuel >= quantum || quantum - fuel > 4096 {
            return Err(Error::Limit);
        }
        match done {
            Ok(false) => continue,
            Ok(true) => return reader.finish().ok_or(Invalid),
            Err(e) if reader.finish().is_none() => return Err(e),
            _ => return Err(Error::Limit),
        }
    }
    Err(Error::Limit)
}

#[test]
fn case_40_fixed_mtime_tar_member_at_exact_limit() -> Check {
    let stream = vector()?;
    for quantum in [1, 31, u64::MAX] {
        let tar = decode(&stream, 2048, quantum)?;
        if tar.len() != 2048
            || tar.get(..2) != Some(b"f\0")
            || tar.get(124..135) != Some(b"00000000010")
            || tar.get(512..520) != Some(b"fixture\n")
            || tar.iter().skip(520).any(|b| *b != 0)
        {
            return Err(Invalid);
        }
    }
    if !matches!(decode(&stream, 2047, 1), Err(Error::Limit)) {
        return Err(Invalid);
    }
    Ok(())
}

#[test]
fn reject_every_truncation_and_corrupt_framing() -> Check {
    let mut stream = vector()?;
    for n in 0..stream.len() {
        if !matches!(
            decode(stream.get(..n).ok_or(Invalid)?, 4096, 9),
            Err(Invalid)
        ) {
            return Err(Invalid);
        }
    }
    // Signature, level, block magic, CRC, randomized flag, primary, end magic,
    // combined CRC and padding. No rejected stream may yield partial output.
    let n = stream.len();
    for (at, mask) in [
        (0, 1),
        (3, 9),
        (4, 2),
        (10, 1),
        (14, 128),
        (14, 1),
        (n - 8, 1),
        (n - 2, 1),
        (n - 1, 1),
    ] {
        *stream.get_mut(at).ok_or(Invalid)? ^= mask;
        if !matches!(decode(&stream, 4096, 1), Err(Invalid)) {
            return Err(Invalid);
        }
        *stream.get_mut(at).ok_or(Invalid)? ^= mask;
    }
    Ok(())
}

#[test]
fn cancellation_and_memory_failure_release_charges() -> Check {
    let stream = vector()?;
    for ticks in [3, 50, 300, 900, 2048, 4000] {
        let b = budget(8192)?;
        let mut d = Decoder::new(&b, 2048);
        if d.poll(&stream, &mut { ticks })?
            || b.used() == 0
            || d.finish().is_some()
            || b.used() != 0
        {
            return Err(Invalid);
        }
    }
    let b = budget(2)?;
    let mut d = Decoder::new(&b, 2048);
    let mut fuel = 100;
    if d.poll(&stream, &mut fuel) != Err(Error::Memory(MemError::Limit(LimitId(11))))
        || fuel != 98
        || d.finish().is_some()
        || b.used() != 0
    {
        return Err(Invalid);
    }
    Ok(())
}

use bz_bits::{fold_crc, BitWriter, Crc, SymbolMap};

fn fields(w: &mut BitWriter, pairs: &[(u32, u8)]) -> Check {
    for &(value, width) in pairs {
        w.put(value, width).map_err(|_| Invalid)?;
    }
    Ok(())
}

// Ascending distinct bytes have primary row zero and last column
// [largest, smallest, ..., second largest]. Use deliberately different code
// widths in the second group to expose a switch before or after symbol 51.
fn stream(blocks: &[&[u8]]) -> Result<KBytes, Error> {
    let mut w = BitWriter::new(&budget(4096)?, 4096);
    fields(&mut w, &[(0x425a_6831, 32)])?;
    let mut combined = 0;
    for &plain in blocks {
        let mut map = SymbolMap::default();
        let mut crc = Crc::new();
        for &byte in plain {
            map.include(byte);
            crc.update(byte);
        }
        let checksum = crc.finish();
        combined = fold_crc(combined, checksum);
        fields(
            &mut w,
            &[(0x3141, 16), (0x5926_5359, 32), (checksum, 32), (0, 25)],
        )?;
        map.put(&mut w).map_err(|_| Invalid)?;
        let n = plain.len() as u32;
        fields(&mut w, &[(2, 3), (1 + n / 50, 15), (0, 1)])?;
        if n == 50 {
            fields(&mut w, &[(2, 2)])?;
        }
        for width in [6, 7] {
            fields(&mut w, &[(width, 5)])?;
            for _ in 0..n + 2 {
                fields(&mut w, &[(0, 1)])?;
            }
        }
        fields(&mut w, &[(if n == 1 { 0 } else { n }, 6)])?;
        for rank in 1..n {
            fields(&mut w, &[(rank + 1, 6)])?;
        }
        fields(&mut w, &[(n + 1, if n == 50 { 7 } else { 6 })])?;
    }
    fields(&mut w, &[(0x1772, 16), (0x4538_5090, 32), (combined, 32)])?;
    w.finish().map_err(|_| Invalid)?;
    w.into_bytes().ok_or(Invalid)
}

#[test]
fn case_30_member_bytes_and_incomplete_archive() -> Check {
    let snap = include_str!("../../test/cases/l16a1-s11/30-bzip-read.snap.json");
    let mut steps = snap.split("\"stdout\": \"").skip(1);
    for byte in [b'A', b'X'] {
        let stdout = steps
            .next()
            .and_then(|s| s.split_once('"'))
            .ok_or(Invalid)?
            .0;
        if decode(&stream(&[&[byte]])?, 1, 1)?.as_slice() != stdout.as_bytes() {
            return Err(Invalid);
        }
    }
    if !matches!(decode(b"BZh9", 0, 1), Err(Invalid)) {
        return Err(Invalid);
    }
    Ok(())
}

#[test]
fn switch_at_fifty_and_fold_unaligned_binary_blocks() -> Check {
    let bytes: Vec<_> = (0..50).collect();
    let data = stream(&[b"A", &bytes, b"\xff"])?;
    let expected = [b"A".as_slice(), &bytes, b"\xff"].concat();
    if decode(&data, 52, 1)?.as_slice() != expected
        || !matches!(decode(&data, 51, 1), Err(Error::Limit))
        || !decode(&stream(&[])?, 0, 1)?.is_empty()
    {
        return Err(Invalid);
    }
    Ok(())
}

// Overwrite a short MSB field in the single-byte test block.
fn patch(bytes: &mut [u8], start: usize, width: usize, value: u32) -> Check {
    for (at, bit) in (start..start + width).zip((0..width).rev()) {
        let byte = bytes.get_mut(at / 8).ok_or(Invalid)?;
        let mask = 0x80 >> (at % 8);
        *byte = (*byte & !mask) | if value >> bit & 1 != 0 { mask } else { 0 };
    }
    Ok(())
}

#[test]
fn validate_dimensions_unary_selectors_and_delta_boundaries() -> Check {
    let mut data = stream(&[b"A"])?;
    for level in b'1'..=b'9' {
        *data.get_mut(3).ok_or(Invalid)? = level;
        if decode(&data, 1, 1)?.as_slice() != b"A" {
            return Err(Invalid);
        }
    }
    for (at, width, value) in [
        (113, 24, 1), // primary outside the actual last column
        (169, 3, 1),
        (169, 3, 7),
        (172, 15, 0),
        (172, 15, 18_003),
        (187, 2, 3), // unary rank reaches group count
        (188, 5, 0),
        (188, 5, 21),
        (188, 7, 1 << 2 | 3),  // decrement below one
        (188, 7, 20 << 2 | 2), // increment past twenty
        (188, 5, 1),           // oversubscribed tree
        (204, 6, 2),           // EOB before any data
        (204, 6, 3),           // unused code
    ] {
        let mut corrupt = data.to_vec();
        patch(&mut corrupt, at, width, value)?;
        if !matches!(decode(&corrupt, 1, 1), Err(Invalid)) {
            return Err(Invalid);
        }
    }
    data.try_push(0)?;
    if !matches!(decode(&data, 1, 1), Err(Invalid)) {
        return Err(Invalid);
    }
    Ok(())
}

#[test]
fn oversized_zero_rank_run_rejected_before_expansion() -> Check {
    let mut data = stream(&[b"A"])?;
    // At level one, 16 RUNA digits represent 65535 bytes. The next
    // RUNA would exceed 100000. No room or time for emitting that run.
    data.try_resize(40, 0)?;
    data.get_mut(26..).ok_or(Invalid)?.fill(0);
    let b = budget(4096)?;
    let mut d = Decoder::new(&b, 200_000);
    let mut fuel = 28;
    if d.poll(&data, &mut fuel) != Err(Invalid) || fuel != 0 || d.finish().is_some() {
        return Err(Invalid);
    }
    Ok(())
}

#[test]
fn a_late_checksum_error_withholds_the_first_block() -> Check {
    let data = stream(&[b"A", b"X"])?;
    // The first block ends at bit 216. Damage either the next block CRC
    // after its 48-bit marker or the last bit of the combined checksum.
    for bit in [216 + 48, data.len() * 8 - 1] {
        let mut corrupt = data.to_vec();
        *corrupt.get_mut(bit / 8).ok_or(Invalid)? ^= 0x80 >> (bit % 8);
        if !matches!(decode(&corrupt, 2, 1), Err(Invalid)) {
            return Err(Invalid);
        }
    }
    Ok(())
}
