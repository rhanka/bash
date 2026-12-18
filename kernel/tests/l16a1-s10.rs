use mem::{Budget, KBytes, LimitId, MemError};
use sentropic_bash_kernel::mem;

#[path = "../src/cmd/parts/bwt.rs"]
mod bwt;
use bwt::{Error, Forward, Inverse, MAX_BLOCK};

type Check = Result<(), Error>;

fn budget(cap: u64) -> Result<Budget, Error> {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| mem::testing::reset(64 << 20));
    Ok(Budget::root(LimitId(10), cap)?)
}

fn drive(mut poll: impl FnMut(&mut u64) -> Result<bool, Error>, quantum: u64) -> Check {
    if poll(&mut 0)? {
        return Err(Error::Invalid);
    }
    for _ in 0..100_000 {
        let mut fuel = quantum;
        if poll(&mut fuel)? {
            return Ok(());
        }
        if quantum - fuel != quantum.min(4096) {
            return Err(Error::Invalid);
        }
    }
    Err(Error::Limit)
}

fn transform(input: &[u8], quantum: u64) -> Result<(KBytes, usize), Error> {
    let b = budget(17 * input.len() as u64)?;
    let mut forward = Forward::new(&b, input.len())?;
    drive(|fuel| forward.poll(input, fuel), quantum)?;
    let (last, primary) = forward.finish().ok_or(Error::Invalid)?;
    let mut inverse = Inverse::new(&b, last.len(), primary)?;
    drive(|fuel| inverse.poll(&last, fuel), quantum)?;
    if inverse.finish().as_deref() != Some(input) {
        return Err(Error::Invalid);
    }
    Ok((last, primary))
}

// Independent comparison sort only for small inputs. Equal rotations keep
// their original order, so position zero must be the first row of its class.
fn check_rotations(input: &[u8]) -> Check {
    let mut rotations = Vec::new();
    for i in 0..input.len() {
        let mut row = input.to_vec();
        row.rotate_left(i);
        rotations.push(row);
    }
    rotations.sort();
    let (last, primary) = transform(input, 1)?;
    if rotations.iter().position(|r| r == input) != Some(primary)
        || !rotations.iter().filter_map(|r| r.last()).eq(last.iter())
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

#[test]
fn cyclic_order_and_inverse_resume_on_one_tick() -> Check {
    for len in 1..=9 {
        for bits in 0..1 << len {
            let bytes: Vec<u8> = (0..len).map(|i| ((bits >> i) & 1) as u8).collect();
            check_rotations(&bytes)?;
        }
    }
    check_rotations(b"banana")?;
    check_rotations(b"abracadabra\0\xff")?;
    check_rotations(&(0..=255).rev().collect::<Vec<_>>())
}

#[test]
fn maximum_periodic_block_has_one_class_and_bounded_polls() -> Check {
    let input = vec![0xff; MAX_BLOCK];
    let (last, primary) = transform(&input, u64::MAX)?;
    if last.as_slice() != input || primary != 0 {
        return Err(Error::Invalid);
    }
    Ok(())
}

#[test]
fn invalid_dimensions_allocation_failure_and_cancellation() -> Check {
    let b = budget(17 * 6 - 1)?;
    if !matches!(Forward::new(&b, 0), Err(Error::Invalid))
        || !matches!(Forward::new(&b, MAX_BLOCK + 1), Err(Error::Invalid))
        || !matches!(Inverse::new(&b, 6, 6), Err(Error::Invalid))
        || !matches!(Inverse::new(&b, 0, 0), Err(Error::Invalid))
        || !matches!(
            Forward::new(&b, 6),
            Err(Error::Memory(MemError::Limit(LimitId(10))))
        )
        || b.used() != 0
    {
        return Err(Error::Invalid);
    }
    let mut f = Forward::new(&b, 5)?;
    let mut i = Inverse::new(&b, 3, 0)?;
    if f.poll(b"ababa", &mut 280)?
        || i.poll(b"xyz", &mut 263)?
        || f.finish().is_some()
        || i.finish().is_some()
        || b.used() != 0
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

use bwt::{RunDecoder, RunEncoder};

fn encode(bytes: &[u8], cap: usize) -> Result<(KBytes, usize), Error> {
    let mut encoder = RunEncoder::new(&budget(cap as u64)?, bytes.len(), cap)?;
    drive(|fuel| encoder.poll(bytes, fuel), 1)?;
    encoder.finish().ok_or(Error::Invalid)
}

fn decode(bytes: &[u8], cap: u64) -> Result<KBytes, Error> {
    let mut decoder = RunDecoder::new(&budget(cap)?, bytes.len(), cap)?;
    drive(|fuel| decoder.poll(bytes, fuel), 1)?;
    decoder.finish().ok_or(Error::Invalid)
}

#[test]
fn marker_and_count_never_straddle_a_block_boundary() -> Check {
    for (cap, consumed, expected) in [
        (3, 3, &b"aaa"[..]),
        (4, 3, b"aaa"),
        (5, 4, b"aaaa\0"),
        (6, 5, b"aaaa\0b"),
        (10, 9, b"aaaa\0bbbb\x01"),
    ] {
        let source = b"aaaabbbbb";
        let (runs, n) = encode(source, cap)?;
        if n != consumed
            || runs.as_slice() != expected
            || source.get(..n) != Some(decode(&runs, n as u64)?.as_slice())
        {
            return Err(Error::Invalid);
        }
    }
    let (runs, n) = encode(&[0; 259], 10)?;
    if n != 259
        || runs.as_slice() != [0, 0, 0, 0, 251, 0, 0, 0, 0, 0]
        || decode(&runs, 259)?.as_slice() != [0; 259]
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

#[test]
fn expansion_is_checked_before_allocation() -> Check {
    let runs = [0xff; 500];
    let b = budget(0)?;
    let mut limited = RunDecoder::new(&b, runs.len(), 25_899)?;
    if limited.poll(&runs, &mut 100) != Err(Error::Limit)
        || limited.finish().is_some()
        || b.used() != 0
        || !matches!(decode(b"xxxx", 4), Err(Error::Invalid))
        || !matches!(decode(b"xxxx\0yyyy", 8), Err(Error::Invalid))
        || decode(&runs, 25_900)?.as_slice() != [0xff; 25_900]
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

#[test]
fn case_29_member_data_and_listings() -> Check {
    let case = include_str!("../../test/cases/l16a1-s10/29-bwt.case.json");
    let snap = include_str!("../../test/cases/l16a1-s10/29-bwt.snap.json");
    let files = case.split_once("\"files\":{").ok_or(Error::Invalid)?.1;
    let mut count = 0;
    for pair in files.split_once('}').ok_or(Error::Invalid)?.0.split(',') {
        let (_, text) = pair.split_once(':').ok_or(Error::Invalid)?;
        let mut body = text.trim_matches('"').as_bytes().to_vec();
        body.resize(512, 0);
        let (runs, n) = encode(&body, MAX_BLOCK)?;
        check_rotations(&runs)?;
        if n != 512 || decode(&runs, 512)?.as_slice() != body {
            return Err(Error::Invalid);
        }
        count += 1;
    }
    for step in snap.split("\"stdout\": \"BZh9").skip(1) {
        let listing = step
            .split_once('"')
            .ok_or(Error::Invalid)?
            .0
            .replace("\\n", "\n");
        check_rotations(listing.as_bytes())?;
        count += 1;
    }
    if count != 6 {
        return Err(Error::Invalid);
    }
    Ok(())
}
