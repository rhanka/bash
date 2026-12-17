mod common;
use sentropic_bash_kernel::{base64, inflate, mem};
#[path = "../src/cmd/parts/def_bits.rs"]
mod def_bits;
#[path = "../src/cmd/parts/def_tree.rs"]
mod def_tree;
#[path = "../src/cmd/parts/deflate.rs"]
mod deflate;
#[path = "../src/cmd/parts/lz77.rs"]
mod lz77;

use deflate::{Encoder, Error};
use mem::{Budget, KBytes, LimitId};

type Check = Result<(), &'static str>;

fn budget() -> Result<Budget, &'static str> {
    // Concurrent matchers would share the native 1 MiB bootstrap ceiling.
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        common::start();
    });
    Budget::root(LimitId(3), 2 << 20).map_err(|_| "budget")
}

fn encode(b: &Budget, level: u8, input: &[u8], cap: u64, slice: u64) -> Result<KBytes, Error> {
    let mut encoder = Encoder::new(b, level, cap)?;
    for _ in 0..2_000_000 {
        let mut fuel = slice;
        let done = encoder.poll(input, &mut fuel)?;
        if fuel > slice || slice - fuel > 4096 || (!done && slice == fuel) {
            return Err(Error::Field);
        }
        if done {
            if !encoder.poll(input, &mut 0)? {
                return Err(Error::Field);
            }
            return encoder.into_output().ok_or(Error::Field);
        }
    }
    Err(Error::Field)
}

fn round_trip(b: &Budget, member: &[u8], plain: &[u8]) -> Check {
    let mut decoder = inflate::Decoder::new(b, plain.len() as u64);
    while !decoder.poll(member, &mut 1).map_err(|_| "invalid gzip")? {}
    let output = decoder.into_output().ok_or("no plaintext")?;
    if output.as_slice() != plain {
        return Err("wrong plaintext");
    }
    Ok(())
}

// Both fixture files contain plain ASCII with no JSON escapes.
fn check_recording(case: &str, snap: &str, levels: [u8; 3], count: bool) -> Check {
    let b = budget()?;
    let data = case.split_once("\"/f\":\"").ok_or("file f")?.1;
    let plain = data.split_once('"').ok_or("end of f")?.0.as_bytes();
    let mut outputs = snap.split("\"stdout\": \"").skip(1);
    for level in levels {
        let field = outputs.next().ok_or("missing observation")?;
        let text = field.split_once('"').ok_or("base64")?.0.replace("\\n", "");
        let limits = base64::Base64Limits {
            max_string_length: 512,
            max_output_size: 512,
            max_array_elements: 512,
        };
        let expected = base64::decode(
            text.as_bytes(),
            base64::Base64DecodeMode::Strict,
            limits,
            &b,
            &mut |_| Ok(()),
        )
        .map_err(|_| "bad snapshot")?;
        let cap = expected.len() as u64;
        let member = encode(&b, level, plain, cap, 1).map_err(|_| "exact cap")?;
        if member.as_slice() != expected.as_slice() {
            return Err("gzip member differs");
        }
        round_trip(&b, member.as_slice(), plain)?;
        if !matches!(encode(&b, level, plain, cap - 1, 4096), Err(Error::Limit)) {
            return Err("compressed size limit");
        }
    }
    if count && (plain.len() != 3720 || !outputs.next().is_some_and(|s| s.starts_with("3720\\n\"")))
    {
        return Err("wrong byte count");
    }
    if outputs.next().is_some() {
        return Err("untested observation");
    }
    Ok(())
}

#[test]
fn dynamic_and_decompressed_count() -> Check {
    check_recording(
        include_str!("../../test/cases/l16a1-s3/13-dynamic.case.json"),
        include_str!("../../test/cases/l16a1-s3/13-dynamic.snap.json"),
        [6, 1, 9],
        true,
    )
}

#[test]
fn fast_best_and_six() -> Check {
    check_recording(
        include_str!("../../test/cases/l16a1-s3/14-levels.case.json"),
        include_str!("../../test/cases/l16a1-s3/14-levels.snap.json"),
        [1, 9, 6],
        false,
    )
}

// Alternate disjoint alphabets so that no three-byte key occurs twice.
fn unique_triples() -> Vec<u8> {
    (0..8192)
        .flat_map(|n| [128 + (n >> 7) as u8, (n & 127) as u8])
        .take(16_383)
        .collect()
}

#[test]
fn fixed_stored_and_cross_block_history() -> Check {
    let b = budget()?;
    let binary: Vec<u8> = (0..=255).collect();
    for (input, marker) in [
        (&b""[..], 3),
        (b"\0\xffabcabcabcabc", 3),
        (binary.as_slice(), 1),
    ] {
        let gzip = encode(&b, 6, input, 512, 1).map_err(|_| "short block")?;
        if gzip.get(10).map(|byte| byte & 7) != Some(marker) {
            return Err("wrong BFINAL or BTYPE");
        }
        round_trip(&b, gzip.as_slice(), input)?;
    }
    let mut mixed = unique_triples();
    mixed.extend_from_slice(&binary);
    let first = encode(&b, 9, &mixed, 20000, 1).map_err(|_| "dynamic then stored")?;
    if first.get(10).map(|byte| byte & 7) != Some(4) {
        return Err("expected a non-final dynamic block");
    }
    round_trip(&b, first.as_slice(), &mixed)?;
    // Revisit the first block across the unaligned boundary.
    let repeated = mixed.repeat(5);
    let a = encode(&b, 6, &repeated, 20000, 7).map_err(|_| "cross-block match")?;
    let z = encode(&b, 6, &repeated, 20000, u64::MAX).map_err(|_| "large fuel")?;
    if a.as_slice() != z.as_slice() {
        return Err("fuel changed the wire bytes");
    }
    round_trip(&b, a.as_slice(), &repeated)
}

#[test]
fn cancellation_and_terminal_errors_release_charges() -> Check {
    let b = budget()?;
    if !matches!(Encoder::new(&b, 0, 100), Err(Error::Field))
        || !matches!(Encoder::new(&b, 1, 9), Err(Error::Limit))
    {
        return Err("bad level or undersized header");
    }
    let mut partial = Encoder::new(&b, 1, 512).map_err(|_| "start")?;
    let initial = b.used();
    if partial.poll(b"abc", &mut 0) != Ok(false) || b.used() != initial {
        return Err("zero fuel advanced");
    }
    if partial.poll(b"abc", &mut 10) != Ok(false)
        || partial.into_output().is_some()
        || b.used() != 0
    {
        return Err("cancellation leaked bytes or budget");
    }
    let mut failed = Encoder::new(&b, 6, 19).map_err(|_| "empty header")?;
    let mut fuel = 512;
    if failed.poll(b"", &mut fuel) != Err(Error::Limit)
        || fuel == 512
        || failed.poll(b"", &mut fuel).is_ok()
        || failed.into_output().is_some()
    {
        return Err("partial trailer escaped");
    }
    b.set_cap(initial - 1);
    if !matches!(
        Encoder::new(&b, 1, 512),
        Err(Error::Memory(mem::MemError::Limit(LimitId(3))))
    ) || b.used() != 0
    {
        return Err("memory cap or cleanup");
    }
    b.set_cap(initial);
    drop(Encoder::new(&b, 1, 512).map_err(|_| "exact allocation cap")?);
    Ok(())
}

// Each fixture concatenates complete Node gzipSync members in level order.
fn check_members(input: &[u8], levels: &[u8], mut expected: &[u8]) -> Check {
    let b = budget()?;
    for &level in levels {
        let slice = if input.len() > 100_000 { 4096 } else { 1 };
        let gzip = encode(&b, level, input, expected.len() as u64, slice)
            .map_err(|_| "zlib fixture encoding")?;
        expected = expected.strip_prefix(gzip.as_slice()).ok_or("gzip bytes differ")?;
    }
    if !expected.is_empty() {
        return Err("unconsumed zlib bytes");
    }
    Ok(())
}

fn noise(size: usize, mut seed: u32) -> Vec<u8> {
    (0..size)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        })
        .collect()
}

#[test]
fn zlib_large_stored_and_coded_blocks() -> Check {
    check_members(
        &vec![b'a'; 65_537],
        &[1, 2, 3, 4, 5, 6, 7, 8, 9],
        include_bytes!("../../test/cases/l16a1-s3/zlib-repeat.gz"),
    )?;
    check_members(
        &noise(65_537, 42),
        &[1, 6],
        include_bytes!("../../test/cases/l16a1-s3/zlib-random.gz"),
    )
}

#[test]
fn zlib_full_buffer_at_eof_and_unaligned_stored_tail() -> Check {
    let mut input = unique_triples();
    check_members(
        &input,
        &[1, 6],
        include_bytes!("../../test/cases/l16a1-s3/zlib-literal.gz"),
    )?;
    input.extend(noise(28, 476));
    check_members(
        &input,
        &[6],
        include_bytes!("../../test/cases/l16a1-s3/zlib-tail.gz"),
    )?;
    // Two literals and 16,381 maximum-length matches force an empty final block.
    check_members(
        &vec![b'a'; 2 + 258 * 16_381],
        &[1, 6],
        include_bytes!("../../test/cases/l16a1-s3/zlib-match.gz"),
    )
}

#[test]
fn lazy_lookahead_survives_a_full_block() -> Check {
    // QAB matches three bytes, but the next position matches the alphabet.
    // The Q literal fills the block before the longer match can be emitted.
    let primer = b"_QAB#%ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut input = unique_triples();
    input.truncate(16_382 - primer.len());
    input.extend_from_slice(primer);
    input.extend_from_slice(b"QABCDEFGHIJKLMNOPQRSTUVWXYZ");
    check_members(
        &input,
        &[6],
        include_bytes!("../../test/cases/l16a1-s3/zlib-lazy.gz"),
    )
}
