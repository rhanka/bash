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
