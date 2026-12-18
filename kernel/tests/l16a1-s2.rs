use sentropic_bash_kernel::{base64, mem};
#[path = "../src/cmd/parts/def_bits.rs"]
mod def_bits;

use def_bits::{distance, fixed_code, length, Bits, Error, Stored};
use mem::{Budget, LimitId, MemError};

fn budget(cap: u64) -> Result<Budget, Error> {
    Budget::root(LimitId(42), cap).map_err(Error::Memory)
}

// The supplied literal runs and matches stop at the A14/A2 boundary.
// Compare the entire raw stream between the ten-byte header and trailer.
fn check_payloads(snapshot: &str, steps: &[&[(&[u8], u16, u16)]]) -> Result<(), Error> {
    let budget = budget(256)?;
    let mut outputs = snapshot.split("\"stdout\": \"").skip(1);
    for tokens in steps {
        let (text, _) = outputs
            .next()
            .and_then(|s| s.split_once("\\n"))
            .ok_or(Error::Field)?;
        let gzip = base64::decode(
            text.as_bytes(),
            base64::Base64DecodeMode::Strict,
            base64::Base64Limits {
                max_string_length: 128,
                max_output_size: 128,
                max_array_elements: 128,
            },
            &budget,
            &mut |_| Ok(()),
        )
        .map_err(|_| Error::Field)?;
        let end = gzip.len().checked_sub(8).ok_or(Error::Field)?;
        let expected = gzip.get(10..end).ok_or(Error::Field)?;
        let mut out = Bits::new(&budget, expected.len());
        out.fixed_start(true)?;
        for &(literals, len, dist) in *tokens {
            for &byte in literals {
                out.fixed_symbol(u16::from(byte))?;
            }
            if len != 0 {
                out.fixed_match(len, dist)?;
            }
        }
        out.fixed_symbol(256)?;
        if &*out.finish()? != expected {
            return Err(Error::Field);
        }
    }
    if outputs.next().is_some() {
        return Err(Error::Field);
    }
    Ok(())
}

#[test]
fn lengths_11() -> Result<(), Error> {
    let abc: &[(&[u8], u16, u16)] = &[(b"abc", 0, 0)];
    check_payloads(
        include_str!("../../test/cases/l16a1-s2/11-lengths.snap.json"),
        &[abc, abc, abc, &[], abc],
    )
}

#[test]
fn matches_12() -> Result<(), Error> {
    check_payloads(
        include_str!("../../test/cases/l16a1-s2/12-matches.snap.json"),
        &[
            &[(b"abracada", 3, 7), (b"a", 54, 11)],
            &[(b"\0\xff\0\x03\x04\x05", 0, 0)],
            &[],
            &[(b"abca", 5, 3)],
        ],
    )
}

#[test]
fn every_length_and_distance_in_rfc_order() -> Result<(), Error> {
    let mut len = 3;
    for symbol in 257u16..=285 {
        let width = if symbol == 285 {
            0
        } else {
            symbol.saturating_sub(261) / 4
        };
        let count = if symbol == 284 { 31 } else { 1 << width };
        for extra in 0..count {
            let code = length(len).ok_or(Error::Field)?;
            if (code.symbol, code.extra, code.width) != (symbol, extra, width as u8) {
                return Err(Error::Field);
            }
            len += 1;
        }
    }
    let mut dist = 1;
    for symbol in 0u16..30 {
        let width = symbol.saturating_sub(2) / 2;
        for extra in 0..1 << width {
            let code = distance(dist).ok_or(Error::Field)?;
            if (code.symbol, code.extra, code.width) != (symbol, extra, width as u8) {
                return Err(Error::Field);
            }
            dist += 1;
        }
    }
    if len != 259
        || dist != 32769
        || length(2).is_some()
        || length(len).is_some()
        || distance(0).is_some()
        || distance(dist).is_some()
        || fixed_code(286).is_some()
    {
        return Err(Error::Field);
    }
    Ok(())
}

#[test]
fn limits_include_pending_bits_and_preserve_the_stream() -> Result<(), Error> {
    let budget = budget(5)?;
    let mut out = Bits::new(&budget, 5);
    out.put(5, 3)?;
    if out.put(2, 1) != Err(Error::Field)
        || out.put(0, 33) != Err(Error::Field)
        || out.put_code(1, 0) != Err(Error::Field)
        || out.put_code(8, 3) != Err(Error::Field)
        || out.fixed_match(258, 0) != Err(Error::Field)
    {
        return Err(Error::Field);
    }
    out.put(0x12345678, 32)?;
    if out.offset() != 3
        || out.fixed_match(257, 32768) != Err(Error::Limit)
        || out.put(0, 6) != Err(Error::Limit)
        || *out.finish()? != [0xc5, 0xb3, 0xa2, 0x91, 0]
    {
        return Err(Error::Field);
    }
    let mut out = Bits::new(&budget, 6);
    out.put(0, 32)?;
    if out.put(0, 9) != Err(Error::Memory(MemError::Limit(LimitId(42)))) || *out.finish()? != [0; 4]
    {
        return Err(Error::Field);
    }
    Ok(())
}

#[test]
fn stored_split_and_resume_one_unit_at_a_time() -> Result<(), Error> {
    let mut input = [0xa5; 65536];
    *input.last_mut().ok_or(Error::Field)? = 0x80;
    let budget = budget(65546)?;
    let mut out = Bits::new(&budget, 65546);
    let mut cursor = Stored::new(true);
    if cursor.poll(&mut out, &input, &mut 0)? || budget.used() != 0 {
        return Err(Error::Field);
    }
    for unit in 1..=65538 {
        let mut fuel = 1;
        if cursor.poll(&mut out, &input, &mut fuel)? != (unit == 65538) || fuel != 0 {
            return Err(Error::Field);
        }
    }
    let mut fuel = 1;
    if !cursor.poll(&mut out, &input, &mut fuel)? || fuel != 1 {
        return Err(Error::Field);
    }
    let bytes = out.finish()?;
    if bytes.get(..5) != Some(&[0, 255, 255, 0, 0])
        || bytes.get(5..65540) != input.get(..65535)
        || bytes.get(65540..) != Some(&[1, 1, 0, 254, 255, 128])
    {
        return Err(Error::Field);
    }
    Ok(())
}

#[test]
fn stored_block_limit_cancellation_and_empty_input() -> Result<(), Error> {
    let budget = budget(65540)?;
    let input = [0; 65535];
    let mut out = Bits::new(&budget, 65539);
    if Stored::new(true).poll(&mut out, &input, &mut 1) != Err(Error::Limit) || budget.used() != 0 {
        return Err(Error::Field);
    }
    let mut out = Bits::new(&budget, 65540);
    let mut fuel = u64::MAX;
    if Stored::new(true).poll(&mut out, &input, &mut fuel)? || u64::MAX - fuel != 4097 {
        return Err(Error::Field);
    }
    drop(out);
    if budget.used() != 0 {
        return Err(Error::Field);
    }
    let mut out = Bits::new(&budget, 7);
    if !Stored::new(false).poll(&mut out, &[], &mut 1)? {
        return Err(Error::Field);
    }
    out.fixed_start(true)?;
    out.fixed_symbol(256)?;
    if *out.finish()? != [0, 0, 0, 255, 255, 3, 0] {
        return Err(Error::Field);
    }
    Ok(())
}

#[test]
fn stored_header_spanning_two_bytes_after_fixed_block() -> Result<(), Error> {
    let mut out = Bits::new(&budget(13)?, 13);
    out.fixed_start(false)?;
    for _ in 0..5 {
        out.fixed_symbol(255)?;
    }
    out.fixed_symbol(256)?;
    if out.offset() != 7
        || !Stored::new(true).poll(&mut out, b"x", &mut 2)?
        || *out.finish()? != [250, 255, 255, 255, 255, 255, 128, 0, 1, 0, 254, 255, 120]
    {
        return Err(Error::Field);
    }
    Ok(())
}

#[test]
fn resumed_copy_cannot_exceed_the_destination_cap() -> Result<(), Error> {
    let budget = budget(32)?;
    let mut out = Bits::new(&budget, 6);
    let mut cursor = Stored::new(true);
    if cursor.poll(&mut out, b"x", &mut 1)?
        || cursor.poll(&mut out, b"", &mut 1) != Err(Error::Field)
        || cursor.poll(&mut Bits::new(&budget, 0), b"x", &mut 1) != Err(Error::Limit)
        || !cursor.poll(&mut out, b"x", &mut 1)?
        || *out.finish()? != [1, 1, 0, 254, 255, 120]
    {
        return Err(Error::Field);
    }
    Ok(())
}
