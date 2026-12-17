//! Resumable RFC 1951/1952 decoding shared by the archive and search commands.
//! Input remains with the caller. No output is released until all members validate.
use crate::mem::{Budget, KBytes, MemError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Format,
    Truncated,
    Header,
    Checksum,
    Size,
    Block,
    Tree,
    Code,
    Distance,
    OutputLimit,
    Memory(MemError),
}

impl From<MemError> for Error {
    fn from(e: MemError) -> Self {
        Self::Memory(e)
    }
}

/// Update a reflected gzip CRC, initialized to zero, returning the finalized value.
pub fn crc32(previous: u32, bytes: &[u8]) -> u32 {
    let mut state = !previous;
    for &b in bytes {
        state ^= u32::from(b);
        for _ in 0..8 {
            state = (state >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(state & 1));
        }
    }
    !state
}

#[derive(Default)]
struct Bits {
    pos: usize,
    buf: u32,
    left: u8,
}

impl Bits {
    fn bytes<'a>(&mut self, input: &'a [u8], n: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(n).ok_or(Error::Truncated)?;
        let data = input.get(self.pos..end).ok_or(Error::Truncated)?;
        self.pos = end;
        Ok(data)
    }

    // Reads at most 16 bits. Never prefetch a byte of the trailer or the next block.
    fn take(&mut self, input: &[u8], count: u8) -> Result<u16, Error> {
        while self.left < count {
            let byte = *input.get(self.pos).ok_or(Error::Truncated)?;
            self.pos += 1;
            self.buf |= u32::from(byte) << self.left;
            self.left += 8;
        }
        let value = self.buf & ((1 << count) - 1);
        self.buf >>= count;
        self.left -= count;
        Ok(value as u16)
    }

    fn align(&mut self) {
        self.left = 0;
        self.buf = 0;
    }

    fn word(&mut self, input: &[u8]) -> Result<u32, Error> {
        let bytes = self.bytes(input, 4)?.try_into().map_err(|_| Error::Truncated)?;
        Ok(u32::from_le_bytes(bytes))
    }
}

/// Symbols sorted by (code length, symbol number). At most 288 literal/length symbols.
struct Tree {
    counts: [u16; 16],
    symbols: [u16; 288],
    depth: u8,
}

impl Tree {
    fn empty() -> Self {
        Self { counts: [0; 16], symbols: [0; 288], depth: 0 }
    }

    fn build(&mut self, lengths: &[u8], complete: bool) -> Result<(), Error> {
        self.counts.fill(0);
        self.depth = 0;
        for &len in lengths {
            if len != 0 {
                *self.counts.get_mut(usize::from(len)).ok_or(Error::Tree)? += 1;
                self.depth = self.depth.max(len);
            }
        }
        let mut free = 1i32;
        let mut offsets = [0usize; 16];
        let mut at = 0;
        for (idx, &count) in self.counts.iter().enumerate().skip(1) {
            free = 2 * free - i32::from(count);
            if free < 0 { return Err(Error::Tree); }
            offsets[idx] = at;
            at += usize::from(count);
        }
        // A single one-bit code or an empty distance alphabet is legal in a data tree.
        if free != 0 && (complete || self.depth > 1) { return Err(Error::Tree); }
        for (sym, &len) in lengths.iter().enumerate() {
            if len != 0 {
                let cursor = &mut offsets[usize::from(len)];
                *self.symbols.get_mut(*cursor).ok_or(Error::Tree)? = sym as u16;
                *cursor += 1;
            }
        }
        Ok(())
    }

    fn symbol(&self, input: &[u8], bits: &mut Bits) -> Result<u16, Error> {
        let (mut code, mut base) = (0u32, 0usize);
        for &count in self.counts.iter().skip(1).take(usize::from(self.depth)) {
            code = 2 * code + u32::from(bits.take(input, 1)?);
            if code < u32::from(count) {
                return self.symbols.get(base + code as usize).copied().ok_or(Error::Code);
            }
            code -= u32::from(count);
            base += usize::from(count);
        }
        Err(Error::Code)
    }
}
