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
