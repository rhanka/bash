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
