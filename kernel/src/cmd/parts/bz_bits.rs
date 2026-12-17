//! Bounded bzip2 bit, checksum and alphabet operations shared by the reader and writer.

use crate::mem::{Budget, KBytes, MemError};

/// A failed write leaves the buffered bits and output bytes unchanged.
pub enum WriteError {
    Field,
    Limit,
    Memory(MemError),
}

/// The cursor borrows the same immutable block stream across polls.
#[derive(Clone)]
pub struct BitReader<'a> {
    input: &'a [u8],
    byte: usize,
    used: u8,
}

impl<'a> BitReader<'a> {
    pub fn new(input: &'a [u8]) -> Self {
        Self { input, byte: 0, used: 0 }
    }

    /// Read up to 32 bits, most significant bit first. Truncation leaves the cursor unchanged.
    pub fn read(&mut self, width: u8) -> Option<u32> {
        if width > 32 {
            return None;
        }
        let (mut byte, mut used, mut left) = (self.byte, self.used, width);
        let mut value = 0;
        while left != 0 {
            let take = left.min(8 - used);
            let next = u32::from(*self.input.get(byte)?);
            value = (value << take) | ((next >> (8 - used - take)) & ((1 << take) - 1));
            used += take;
            if used == 8 {
                byte += 1;
                used = 0;
            }
            left -= take;
        }
        (self.byte, self.used) = (byte, used);
        Some(value)
    }
}

/// Buffered MSB writer. The limit includes the final zero-padded byte.
pub struct BitWriter {
    bytes: KBytes,
    cap: usize,
    pending: u8,
    used: u8,
}

impl BitWriter {
    pub fn new(budget: &Budget, cap: usize) -> Self {
        Self { bytes: KBytes::new_in(budget), cap, pending: 0, used: 0 }
    }

    pub fn put(&mut self, value: u32, width: u8) -> Result<(), WriteError> {
        if width > 32 || (width < 32 && value >> width != 0) {
            return Err(WriteError::Field);
        }
        if width == 0 {
            return Ok(());
        }
        self.reserve_bits(usize::from(width))?;
        let total = self.used + width;
        let bits = (u64::from(self.pending) << width) | u64::from(value);
        let aligned = bits << (64 - total);
        let bytes = aligned.to_be_bytes();
        let whole = usize::from(total / 8);
        self.bytes
            .try_extend_from_slice(bytes.get(..whole).ok_or(WriteError::Field)?)
            .map_err(WriteError::Memory)?;
        self.used = total % 8;
        self.pending = (bits & ((1 << self.used) - 1)) as u8;
        Ok(())
    }

    fn reserve_bits(&mut self, width: usize) -> Result<(), WriteError> {
        let remaining = self.cap - self.bytes.len();
        let additional = (usize::from(self.used) + width).div_ceil(8);
        if additional > remaining {
            return Err(WriteError::Limit);
        }
        self.bytes.try_reserve(additional).map_err(WriteError::Memory)
    }

    /// Pad the final byte with zero bits, leaving the writer available on failure.
    pub fn finish(&mut self) -> Result<&[u8], WriteError> {
        let padding = (8 - self.used) % 8;
        self.put(0, padding)?;
        Ok(&self.bytes)
    }

    /// Call after finishing to transfer ownership of the charged output.
    pub fn into_bytes(self) -> Option<KBytes> {
        (self.used == 0).then_some(self.bytes)
    }
}

/// Non-reflected block CRC with all-one initial state and final complement.
pub struct Crc(u32);

impl Crc {
    pub fn new() -> Self {
        Self(u32::MAX)
    }

    /// Process one original byte so callers can charge work and yield between updates.
    pub fn update(&mut self, byte: u8) {
        self.0 ^= u32::from(byte) << 24;
        for _ in 0..8 {
            self.0 = (self.0 << 1) ^ (0x04c1_1db7 & 0u32.wrapping_sub(self.0 >> 31));
        }
    }

    pub fn finish(self) -> u32 {
        !self.0
    }
}

pub fn fold_crc(combined: u32, block: u32) -> u32 {
    combined.rotate_left(1) ^ block
}
