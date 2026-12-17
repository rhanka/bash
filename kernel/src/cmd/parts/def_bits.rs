//! RFC 1951 output. The caller charges each bounded field or token and checks
//! for cancellation between calls. Stored data uses a separate fuel cursor.

use crate::mem::{Budget, KBytes, MemError};

#[cfg_attr(test, derive(Debug))]
#[derive(PartialEq, Eq)]
pub enum Error {
    Field,
    Limit,
    Memory(MemError),
}

/// Low bits first. Even a partial byte counts against the compressed output cap.
pub struct Bits {
    bytes: KBytes,
    cap: usize,
    pending: u8,
    used: u8,
}

impl Bits {
    pub fn new(budget: &Budget, cap: usize) -> Self {
        Self {
            bytes: KBytes::new_in(budget),
            cap,
            pending: 0,
            used: 0,
        }
    }

    /// Position within the current byte, for computing block costs.
    pub fn offset(&self) -> u8 {
        self.used
    }

    fn reserve(&mut self, additional: usize) -> Result<(), Error> {
        if additional > self.cap - self.bytes.len() {
            return Err(Error::Limit);
        }
        self.bytes.try_reserve(additional).map_err(Error::Memory)
    }

    /// Reject oversized values without changing the stream.
    pub fn put(&mut self, value: u32, count: u8) -> Result<(), Error> {
        if count > 32 || (count < 32 && value >> count != 0) {
            return Err(Error::Field);
        }
        let total = self.used + count;
        self.reserve(usize::from(total.div_ceil(8)))?;
        let bits = u64::from(self.pending) | (u64::from(value) << self.used);
        let whole = total / 8;
        let bytes = bits.to_le_bytes();
        self.bytes
            .try_extend_from_slice(bytes.get(..usize::from(whole)).ok_or(Error::Field)?)
            .map_err(Error::Memory)?;
        self.pending = (bits >> (whole * 8)) as u8;
        self.used = total % 8;
        Ok(())
    }

    /// Huffman codes alone go most significant bit first (§3.1.1).
    pub fn put_code(&mut self, code: u16, width: u8) -> Result<(), Error> {
        if !(1..=15).contains(&width) || code >> width != 0 {
            return Err(Error::Field);
        }
        self.put(u32::from(code.reverse_bits() >> (16 - width)), width)
    }

    pub fn align(&mut self) -> Result<(), Error> {
        self.put(0, (8 - self.used) % 8)
    }

    pub fn finish(mut self) -> Result<KBytes, Error> {
        self.align()?;
        Ok(self.bytes)
    }
}

/// A match field for either Huffman alphabet. Extra bits are sent verbatim.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Code {
    pub symbol: u16,
    pub extra: u16,
    pub width: u8,
}

// Lengths have four symbols per extra-bit width and distances have two.
// Keep the leading three or two bits respectively. Each time the width
// increases, the high bits restart at 4 or 2.
fn grouped(value: u16, base: u16, shift: u8) -> Code {
    let width = (value.max(1).ilog2() as u8).saturating_sub(shift);
    Code {
        symbol: base + (value >> width) + (u16::from(width) << shift),
        extra: value & ((1 << width) - 1),
        width,
    }
}

pub fn length(len: u16) -> Option<Code> {
    match len {
        3..=257 => Some(grouped(len - 3, 257, 2)),
        258 => Some(Code {
            symbol: 285,
            extra: 0,
            width: 0,
        }),
        _ => None,
    }
}

pub fn distance(dist: u16) -> Option<Code> {
    (1..=32768).contains(&dist).then(|| grouped(dist - 1, 0, 1))
}
