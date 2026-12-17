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

struct Alphabet {
    literals: Tree,
    distances: Tree,
}

impl Alphabet {
    fn fixed(&mut self) -> Result<(), Error> {
        let mut lengths = [8; 288];
        lengths[144..256].fill(9);
        lengths[256..280].fill(7);
        self.literals.build(&lengths, true)?;
        self.distances.build(&[5; 32], true)
    }

    // One bounded header per step: 19 code lengths, then at most 286 + 30 lengths.
    fn dynamic(&mut self, input: &[u8], bits: &mut Bits) -> Result<(), Error> {
        const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
        let nl = 257 + usize::from(bits.take(input, 5)?);
        let nd = 1 + usize::from(bits.take(input, 5)?);
        if nl > 286 || nd > 30 { return Err(Error::Tree); }
        let nc = 4 + usize::from(bits.take(input, 4)?);
        let mut lengths = [0u8; 316];
        for &idx in ORDER.iter().take(nc) {
            lengths[idx] = bits.take(input, 3)? as u8;
        }
        // Reuse the literal table while reading the length alphabet.
        self.literals.build(&lengths[..19], true)?;
        let mut i = 0;
        let end = nl + nd;
        while i < end {
            let (len, copies) = match self.literals.symbol(input, bits)? {
                n @ 0..=15 => (n as u8, 1),
                16 if i > 0 => (lengths[i - 1], 3 + bits.take(input, 2)?),
                17 => (0, 3 + bits.take(input, 3)?),
                18 => (0, 11 + bits.take(input, 7)?),
                _ => return Err(Error::Tree),
            };
            let next = i + usize::from(copies);
            if next > end { return Err(Error::Tree); }
            lengths[i..next].fill(len);
            i = next;
        }
        if lengths[256] == 0 { return Err(Error::Tree); }
        self.literals.build(&lengths[..nl], false)?;
        self.distances.build(&lengths[nl..end], false)
    }

    fn pair(&self, code: u16, input: &[u8], bits: &mut Bits) -> Result<(usize, usize), Error> {
        let length = match code {
            257..=264 => code - 254,
            265..=284 => {
                // Four adjacent bases for each extra-bit width, starting at 11,13,15,17.
                let extra = 1 + ((code - 265) / 4) as u8;
                3 + ((4 + (code - 265) % 4) << extra) + bits.take(input, extra)?
            }
            285 => 258,
            _ => return Err(Error::Code),
        };
        let distance = match self.distances.symbol(input, bits)? {
            n @ 0..=3 => n + 1,
            n @ 4..=29 => {
                let extra = (n / 2 - 1) as u8;
                1 + ((2 + n % 2) << extra) + bits.take(input, extra)?
            }
            _ => return Err(Error::Distance),
        };
        Ok((usize::from(length), usize::from(distance)))
    }
}
