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

#[derive(Clone, Copy)]
enum Phase {
    Header,
    Fields(u8),
    Extra(usize, u8),
    String(u8),
    Block,
    Stored(usize),
    Codes,
    Trailer,
    Padding,
    Done,
    Failed(Error),
}

/// Decoder for a complete gzip byte slice. Each poll can suspend between bounded steps.
pub struct Decoder {
    phase: Phase,
    bits: Bits,
    alphabet: Alphabet,
    final_block: bool,
    crc: u32,
    start: usize,
    cap: u64,
    out: KBytes,
}

impl Decoder {
    /// The caller caps compressed input. The output cap applies across all members.
    pub fn new(budget: &Budget, output_cap: u64) -> Self {
        Self {
            phase: Phase::Header,
            bits: Bits::default(),
            alphabet: Alphabet { literals: Tree::empty(), distances: Tree::empty() },
            final_block: false,
            crc: 0,
            start: 0,
            cap: output_cap,
            out: KBytes::new_in(budget),
        }
    }

    fn header(&mut self, input: &[u8]) -> Result<Phase, Error> {
        let tail = input.get(self.bits.pos..).ok_or(Error::Truncated)?;
        if !tail.starts_with(&[0x1f, 0x8b]) { return Err(Error::Format); }
        let bytes = self.bits.bytes(input, 10)?;
        let flags = bytes[3];
        if bytes[2] != 8 || flags & 0xe0 != 0 { return Err(Error::Header); }
        self.crc = crc32(0, bytes);
        self.start = self.out.len();
        Ok(Phase::Fields(flags))
    }

    fn fields(&mut self, input: &[u8], flags: u8) -> Result<Phase, Error> {
        if flags & 4 != 0 {
            let pair = self.bits.bytes(input, 2)?;
            self.crc = crc32(self.crc, pair);
            let size = u16::from_le_bytes([pair[0], pair[1]]);
            return Ok(Phase::Extra(usize::from(size), flags & !4));
        }
        if flags & 8 != 0 { return Ok(Phase::String(flags & !8)); }
        if flags & 16 != 0 { return Ok(Phase::String(flags & !16)); }
        if flags & 2 != 0 && self.bits.take(input, 16)? != self.crc as u16 {
            return Err(Error::Header);
        }
        self.crc = 0;
        Ok(Phase::Block)
    }

    fn field_bytes(&mut self, input: &[u8], left: usize, flags: u8) -> Result<Phase, Error> {
        let n = left.min(256);
        self.crc = crc32(self.crc, self.bits.bytes(input, n)?);
        if left == n { Ok(Phase::Fields(flags)) } else { Ok(Phase::Extra(left - n, flags)) }
    }

    fn field_string(&mut self, input: &[u8], flags: u8) -> Result<Phase, Error> {
        let tail = input.get(self.bits.pos..).ok_or(Error::Truncated)?;
        if tail.is_empty() { return Err(Error::Truncated); }
        let end = tail.iter().take(256).position(|&b| b == 0);
        let n = end.map_or(tail.len().min(256), |i| i + 1);
        self.crc = crc32(self.crc, self.bits.bytes(input, n)?);
        if end.is_some() { Ok(Phase::Fields(flags)) } else { Ok(Phase::String(flags)) }
    }

    fn trailer(&mut self, input: &[u8]) -> Result<Phase, Error> {
        self.bits.align();
        if self.bits.word(input)? != self.crc { return Err(Error::Checksum); }
        if self.bits.word(input)? != (self.out.len() - self.start) as u32 {
            return Err(Error::Size);
        }
        self.padding(input)
    }

    // Only skip zeros after a verified trailer. Leave the next magic for header().
    fn padding(&mut self, input: &[u8]) -> Result<Phase, Error> {
        let tail = input.get(self.bits.pos..).ok_or(Error::Truncated)?;
        for &byte in tail.iter().take(256) {
            if byte != 0 { return Ok(Phase::Header); }
            self.bits.pos += 1;
        }
        Ok(if self.bits.pos == input.len() { Phase::Done } else { Phase::Padding })
    }
}

impl Decoder {
    fn block(&mut self, input: &[u8]) -> Result<Phase, Error> {
        self.final_block = self.bits.take(input, 1)? != 0;
        match self.bits.take(input, 2)? {
            0 => {
                self.bits.align();
                let n = self.bits.take(input, 16)?;
                if self.bits.take(input, 16)? != !n { return Err(Error::Block); }
                return Ok(Phase::Stored(usize::from(n)));
            }
            1 => self.alphabet.fixed()?,
            2 => self.alphabet.dynamic(input, &mut self.bits)?,
            _ => return Err(Error::Block),
        }
        Ok(Phase::Codes)
    }

    fn end_block(&self) -> Phase {
        if self.final_block { Phase::Trailer } else { Phase::Block }
    }

    fn append(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if bytes.len() as u64 > self.cap.saturating_sub(self.out.len() as u64) {
            return Err(Error::OutputLimit);
        }
        self.out.try_extend_from_slice(bytes)?;
        self.crc = crc32(self.crc, bytes);
        Ok(())
    }

    fn code(&mut self, input: &[u8]) -> Result<Phase, Error> {
        let sym = self.alphabet.literals.symbol(input, &mut self.bits)?;
        match sym {
            0..=255 => self.append(&[sym as u8])?,
            256 => return Ok(self.end_block()),
            _ => {
                let (len, distance) = self.alphabet.pair(sym, input, &mut self.bits)?;
                let source = self.out.len().checked_sub(distance).ok_or(Error::Distance)?;
                if source < self.start { return Err(Error::Distance); }
                // Overlapping matches repeat their first distance bytes.
                let history = self.out.as_slice().get(source..).ok_or(Error::Distance)?;
                let mut buf = [0u8; 258];
                let dest = buf.get_mut(..len).ok_or(Error::Code)?;
                for (b, &src) in dest.iter_mut().zip(history.iter().cycle()) {
                    *b = src;
                }
                self.append(dest)?;
            }
        }
        Ok(Phase::Codes)
    }

    fn step(&mut self, input: &[u8]) -> Result<Phase, Error> {
        match self.phase {
            Phase::Header => self.header(input),
            Phase::Fields(flags) => self.fields(input, flags),
            Phase::Extra(n, flags) => self.field_bytes(input, n, flags),
            Phase::String(flags) => self.field_string(input, flags),
            Phase::Block => self.block(input),
            Phase::Codes => self.code(input),
            Phase::Stored(left) => {
                let n = left.min(256);
                let bytes = self.bits.bytes(input, n)?;
                self.append(bytes)?;
                Ok(if n == left { self.end_block() } else { Phase::Stored(left - n) })
            }
            Phase::Trailer => self.trailer(input),
            Phase::Padding => self.padding(input),
            Phase::Done => Ok(Phase::Done),
            Phase::Failed(e) => Err(e),
        }
    }

    /// Pass the same complete input on every poll. One unit covers one header step,
    /// block setup, stored chunk, data symbol (including a match), or trailer with up to 256 padding bytes.
    /// Each additional padding chunk costs another unit.
    pub fn poll(&mut self, input: &[u8], fuel: &mut u64) -> Result<bool, Error> {
        loop {
            match self.phase {
                Phase::Done => return Ok(true),
                Phase::Failed(e) => return Err(e),
                _ if *fuel == 0 => return Ok(false),
                _ => {}
            }
            *fuel -= 1;
            self.phase = match self.step(input) {
                Ok(phase) => phase,
                Err(e) => {
                    self.phase = Phase::Failed(e);
                    return Err(e);
                }
            };
        }
    }

    /// Only a successful terminal state can hand the staged bytes to a command.
    pub fn into_output(self) -> Option<KBytes> {
        matches!(self.phase, Phase::Done).then_some(self.out)
    }
}

#[cfg(test)]
mod tests;
