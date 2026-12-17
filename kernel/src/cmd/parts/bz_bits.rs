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
        Self {
            input,
            byte: 0,
            used: 0,
        }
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
        Self {
            bytes: KBytes::new_in(budget),
            cap,
            pending: 0,
            used: 0,
        }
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
        self.bytes
            .try_reserve(additional)
            .map_err(WriteError::Memory)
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

const MAX_SYMBOLS: usize = 258;
const MAX_BITS: usize = 20;

/// Canonical codes sorted by length, then by symbol number.
pub struct Huffman {
    counts: [usize; MAX_BITS + 1],
    symbols: [u16; MAX_SYMBOLS],
    max_bits: usize,
}

impl Huffman {
    /// Reject empty and oversubscribed tables. Incomplete tables can leave unused prefixes.
    pub fn new(lengths: &[u8]) -> Option<Self> {
        if lengths.is_empty() || lengths.len() > MAX_SYMBOLS {
            return None;
        }
        let mut counts = [0; MAX_BITS + 1];
        let mut max_bits = 0;
        for &length in lengths {
            let length = usize::from(length);
            if length == 0 {
                return None;
            }
            *counts.get_mut(length)? += 1;
            max_bits = max_bits.max(length);
        }

        let mut slots = 1usize;
        let mut offsets = [0; MAX_BITS + 1];
        let mut offset = 0;
        for (&count, start) in counts.iter().zip(offsets.iter_mut()).skip(1) {
            slots = (slots * 2).checked_sub(count)?;
            *start = offset;
            offset += count;
        }

        let mut symbols = [0; MAX_SYMBOLS];
        for (symbol, &length) in lengths.iter().enumerate() {
            let position = offsets.get_mut(usize::from(length))?;
            *symbols.get_mut(*position)? = symbol as u16;
            *position += 1;
        }
        Some(Self {
            counts,
            symbols,
            max_bits,
        })
    }

    /// Decode at most 20 bits. An invalid prefix or truncation leaves the reader unchanged.
    pub fn read(&self, reader: &mut BitReader<'_>) -> Option<u16> {
        let mut cursor = reader.clone();
        let (mut code, mut first, mut offset) = (0, 0, 0);
        for &count in self.counts.iter().skip(1).take(self.max_bits) {
            code = (code << 1) | cursor.read(1)? as usize;
            if let Some(index) = code.checked_sub(first).filter(|&index| index < count) {
                let symbol = *self.symbols.get(offset + index)?;
                *reader = cursor;
                return Some(symbol);
            }
            offset += count;
            first = (first + count) << 1;
        }
        None
    }

    /// Fill the writer's canonical code values in original symbol order.
    /// Widths remain in the length array supplied to the constructor.
    pub fn codes(&self, codes: &mut [u32]) -> Option<()> {
        if codes.len() != self.counts.iter().sum() {
            return None;
        }
        let (mut offset, mut first) = (0, 0);
        for &count in self.counts.iter().skip(1).take(self.max_bits) {
            let group = self.symbols.get(offset..offset + count)?;
            for (index, &symbol) in group.iter().enumerate() {
                *codes.get_mut(usize::from(symbol))? = (first + index) as u32;
            }
            offset += count;
            first = (first + count) << 1;
        }
        Some(())
    }
}

/// Sixteen groups of sixteen byte values in wire order, with the lowest value at the MSB.
#[derive(Default)]
pub struct SymbolMap([u16; 16]);

impl SymbolMap {
    pub fn include(&mut self, byte: u8) {
        if let Some(group) = self.0.get_mut(usize::from(byte / 16)) {
            *group |= 0x8000 >> (byte % 16);
        }
    }

    pub fn read(reader: &mut BitReader<'_>) -> Option<Self> {
        let mut cursor = reader.clone();
        let groups = cursor.read(16)? as u16;
        let mut map = Self::default();
        for (index, group) in map.0.iter_mut().enumerate() {
            if groups & (0x8000 >> index) != 0 {
                *group = cursor.read(16)? as u16;
            }
        }
        *reader = cursor;
        Some(map)
    }

    pub fn put(&self, writer: &mut BitWriter) -> Result<(), WriteError> {
        let groups = self
            .0
            .iter()
            .fold(0u16, |mask, &group| (mask << 1) | u16::from(group != 0));
        writer.reserve_bits(16 * (1 + groups.count_ones() as usize))?;
        writer.put(u32::from(groups), 16)?;
        for &group in self.0.iter().filter(|&&group| group != 0) {
            writer.put(u32::from(group), 16)?;
        }
        Ok(())
    }

    /// Initialize a dense move-to-front alphabet in ascending byte order.
    pub fn alphabet<'a>(&self, storage: &'a mut [u8; 256]) -> Option<&'a mut [u8]> {
        let mut len = 0;
        for (index, &group) in self.0.iter().enumerate() {
            let mut pending = group;
            while pending != 0 {
                let bit = pending.leading_zeros();
                *storage.get_mut(len)? = (index * 16 + bit as usize) as u8;
                pending &= !(0x8000 >> bit);
                len += 1;
            }
        }
        storage.get_mut(..len)
    }
}

/// Decode one rank and move the selected byte to the front. A bad rank leaves the list intact.
pub fn mtf_take(alphabet: &mut [u8], rank: usize) -> Option<u8> {
    if alphabet.len() > 256 {
        return None;
    }
    let prefix = alphabet.get_mut(..=rank)?;
    let symbol = *prefix.last()?;
    prefix.rotate_right(1);
    Some(symbol)
}

/// Find a byte's rank and move it to the front. A missing byte leaves the list intact.
pub fn mtf_rank(alphabet: &mut [u8], symbol: u8) -> Option<usize> {
    if alphabet.len() > 256 {
        return None;
    }
    let rank = alphabet.iter().position(|&byte| byte == symbol)?;
    mtf_take(alphabet, rank)?;
    Some(rank)
}
