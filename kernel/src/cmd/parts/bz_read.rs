//! Resumable bzip2 reader for tar. The frame owns its input separately so no
//! borrowed cursor survives a yield. Charge spent fuel even on error, check
//! should_yield between polls and drop the decoder to cancel.
pub(crate) use super::bwt::Error;
use super::bwt::{Inverse, RunDecoder};
use super::bz_bits::{fold_crc, mtf_take, BitReader, Crc, Huffman, SymbolMap};
use crate::mem::{Budget, KBytes, KVec};
use Error::Invalid;

type Result<T> = core::result::Result<T, Error>;

// Keep the wire offset alongside A16's borrowing reader. Variable-width
// symbols advance by their transmitted length, including across group changes.
struct Wire<'a> {
    bits: BitReader<'a>,
    pos: u64,
}

impl<'a> Wire<'a> {
    fn resume(input: &'a [u8], pos: u64) -> Result<Self> {
        let byte = usize::try_from(pos / 8).map_err(|_| Invalid)?;
        let mut bits = BitReader::new(input.get(byte..).ok_or(Invalid)?);
        bits.read((pos % 8) as u8).ok_or(Invalid)?;
        Ok(Self { bits, pos })
    }

    fn read(&mut self, n: u8) -> Result<u32> {
        let value = self.bits.read(n).ok_or(Invalid)?;
        self.pos += u64::from(n);
        Ok(value)
    }

    fn map(&mut self) -> Result<SymbolMap> {
        let mask = self.bits.clone().read(16).ok_or(Invalid)?;
        let map = SymbolMap::read(&mut self.bits).ok_or(Invalid)?;
        self.pos += 16 * u64::from(1 + mask.count_ones());
        Ok(map)
    }
}

struct Tables {
    selectors: KBytes,
    order: [u8; 6],
    groups: KVec<(Huffman, [u8; 258])>,
    lengths: [u8; 258],
    width: u8,
    index: usize,
}

impl Tables {
    fn new(wire: &mut Wire, budget: &Budget) -> Result<Self> {
        let groups = wire.read(3)? as usize;
        let count = wire.read(15)? as usize;
        if !(2..=6).contains(&groups) || !(1..=18_002).contains(&count) {
            return Err(Invalid);
        }
        Ok(Self {
            selectors: KBytes::with_capacity_in(count, budget)?,
            order: [0, 1, 2, 3, 4, 5],
            groups: KVec::with_capacity_in(groups, budget)?,
            lengths: [0; 258],
            width: 0,
            index: 0,
        })
    }

    // One bounded unary selector, initial width, delta or length per tick.
    fn step(&mut self, wire: &mut Wire, symbols: usize) -> Result<bool> {
        let count = self.groups.capacity();
        if self.selectors.len() < self.selectors.capacity() {
            let mut rank = 0;
            while wire.read(1)? != 0 {
                rank += 1;
                if rank >= count {
                    return Err(Invalid);
                }
            }
            self.selectors
                .try_push(mtf_take(&mut self.order, rank).ok_or(Invalid)?)?;
            return Ok(false);
        } else if self.width == 0 {
            self.width = wire.read(5)? as u8;
        } else if wire.read(1)? != 0 {
            if wire.read(1)? == 0 {
                self.width += 1;
            } else {
                self.width -= 1;
            }
        } else {
            *self.lengths.get_mut(self.index).ok_or(Invalid)? = self.width;
            self.index += 1;
            if self.index == symbols {
                let table =
                    Huffman::new(self.lengths.get(..symbols).ok_or(Invalid)?).ok_or(Invalid)?;
                self.groups.try_push((table, self.lengths))?;
                self.index = 0;
                self.width = 0;
                return Ok(self.groups.len() == count);
            }
            return Ok(false);
        }
        if !(1..=20).contains(&self.width) {
            return Err(Invalid);
        }
        Ok(false)
    }

    fn symbol(&mut self, wire: &mut Wire) -> Result<usize> {
        let selector = *self.selectors.get(self.index / 50).ok_or(Invalid)?;
        let (table, lengths) = self.groups.get(usize::from(selector)).ok_or(Invalid)?;
        let symbol = usize::from(table.read(&mut wire.bits).ok_or(Invalid)?);
        wire.pos += u64::from(*lengths.get(symbol).ok_or(Invalid)?);
        self.index += 1;
        Ok(symbol)
    }
}

struct Block {
    tables: Tables,
    alphabet: [u8; 256],
    used: usize,
    ready: bool,
    pending: Option<usize>,
    run: usize,
    weight: usize,
    primary: usize,
}

impl Block {
    fn new(wire: &mut Wire, budget: &Budget, max: usize) -> Result<Self> {
        // Obsolete randomized blocks are outside the supported format.
        if wire.read(1)? != 0 {
            return Err(Invalid);
        }
        let primary = wire.read(24)? as usize;
        if primary >= max {
            return Err(Invalid);
        }
        let mut alphabet = [0; 256];
        let used = wire.map()?.alphabet(&mut alphabet).ok_or(Invalid)?.len();
        if used == 0 {
            return Err(Invalid);
        }
        Ok(Self {
            tables: Tables::new(wire, budget)?,
            alphabet,
            used,
            ready: false,
            pending: None,
            run: 0,
            weight: 1,
            primary,
        })
    }

    // RUNA and RUNB are little-endian digits 1 and 2. Check the whole
    // count before emitting a run. Keep its terminating symbol across yields.
    fn step(&mut self, wire: &mut Wire, last: &mut KBytes, max: usize) -> Result<bool> {
        if !self.ready {
            self.ready = self.tables.step(wire, self.used + 2)?;
            return Ok(false);
        }
        if self.pending.is_none() {
            let symbol = self.tables.symbol(wire)?;
            if symbol < 2 {
                // weight - 1 <= run <= max (at most 900000) before each digit.
                self.run += (symbol + 1) * self.weight;
                if self.run > max - last.len() {
                    return Err(Invalid);
                }
                self.weight *= 2;
                return Ok(false);
            }
            self.pending = Some(symbol);
        }
        let alphabet = self.alphabet.get_mut(..self.used).ok_or(Invalid)?;
        if self.run != 0 {
            last.try_push(*alphabet.first().ok_or(Invalid)?)?;
            self.run -= 1;
        } else {
            self.weight = 1;
            let symbol = self.pending.take().ok_or(Invalid)?;
            if symbol == self.used + 1 {
                return Ok(true);
            }
            if last.len() == max {
                return Err(Invalid);
            }
            last.try_push(mtf_take(alphabet, symbol - 1).ok_or(Invalid)?)?;
        }
        Ok(false)
    }
}

enum Stage {
    Header,
    Marker,
    Read(Block),
    Invert(Option<Inverse>),
    Expand(Option<RunDecoder>),
    Check(Crc, usize),
    Done,
    Failed,
}

pub(crate) struct Decoder {
    stage: Stage,
    pos: u64,
    max: usize,
    expected: u32,
    combined: u32,
    block: KBytes,
    output: KBytes,
    cap: u64,
}

impl Decoder {
    /// The caller checks the compressed input cap before starting.
    pub(crate) fn new(budget: &Budget, output_cap: u64) -> Self {
        Self {
            stage: Stage::Header,
            pos: 0,
            max: 0,
            expected: 0,
            combined: 0,
            block: KBytes::new_in(budget),
            output: KBytes::new_in(budget),
            cap: output_cap,
        }
    }

    #[inline(never)]
    fn marker(&mut self, wire: &mut Wire) -> Result<Stage> {
        let magic = (wire.read(16)?, wire.read(32)?);
        self.expected = wire.read(32)?;
        match magic {
            (0x3141, 0x5926_5359) => Ok(Stage::Read(Block::new(
                wire,
                self.output.budget(),
                self.max,
            )?)),
            (0x1772, 0x4538_5090) if self.expected == self.combined => {
                let pad = (8 - wire.pos % 8) % 8;
                if wire.read(pad as u8)? != 0 || wire.bits.read(1).is_some() {
                    return Err(Invalid);
                }
                Ok(Stage::Done)
            }
            _ => Err(Invalid),
        }
    }
}

impl Decoder {
    /// Supply the same immutable stream each time. Errors are terminal.
    #[inline(never)]
    pub(crate) fn poll(&mut self, input: &[u8], fuel: &mut u64) -> Result<bool> {
        let quota = (*fuel).min(4096);
        let mut left = quota;
        let result = self.advance(input, &mut left);
        *fuel -= quota - left;
        if result.is_err() {
            self.stage = Stage::Failed;
        }
        result
    }

    fn advance(&mut self, input: &[u8], left: &mut u64) -> Result<bool> {
        let mut wire = Wire::resume(input, self.pos)?;
        while *left != 0 {
            let budget = self.output.budget();
            if !matches!(
                self.stage,
                Stage::Invert(_) | Stage::Expand(_) | Stage::Done
            ) {
                *left -= 1;
            }
            self.stage = match &mut self.stage {
                Stage::Header => {
                    if wire.read(24)? != 0x425a68 {
                        return Err(Invalid);
                    }
                    let level = wire.read(8)? as u8;
                    if !matches!(level, b'1'..=b'9') {
                        return Err(Invalid);
                    }
                    self.max = usize::from(level - b'0') * 100_000;
                    Stage::Marker
                }
                Stage::Marker => self.marker(&mut wire)?,
                Stage::Read(data) => {
                    if !data.step(&mut wire, &mut self.block, self.max)? {
                        continue;
                    }
                    Stage::Invert(Some(Inverse::new(budget, self.block.len(), data.primary)?))
                }
                Stage::Invert(state) => {
                    if !state.as_mut().ok_or(Invalid)?.poll(&self.block, left)? {
                        break;
                    }
                    self.block = state.take().and_then(Inverse::finish).ok_or(Invalid)?;
                    let remaining = self.cap - self.output.len() as u64;
                    Stage::Expand(Some(RunDecoder::new(budget, self.block.len(), remaining)?))
                }
                Stage::Expand(state) => {
                    if !state.as_mut().ok_or(Invalid)?.poll(&self.block, left)? {
                        break;
                    }
                    self.block = state.take().and_then(RunDecoder::finish).ok_or(Invalid)?;
                    Stage::Check(Crc::new(), 0)
                }
                Stage::Check(crc, at) => {
                    if let Some(&byte) = self.block.get(*at) {
                        crc.update(byte);
                        // Transfer the first block without a second allocation.
                        if !self.output.is_empty() {
                            self.output.try_push(byte)?;
                        }
                        *at += 1;
                        continue;
                    }
                    if core::mem::replace(crc, Crc::new()).finish() != self.expected {
                        return Err(Invalid);
                    }
                    self.combined = fold_crc(self.combined, self.expected);
                    let bytes = core::mem::replace(&mut self.block, KBytes::new_in(budget));
                    if self.output.is_empty() {
                        self.output = bytes;
                    }
                    Stage::Marker
                }
                Stage::Done => break,
                Stage::Failed => return Err(Invalid),
            };
        }
        self.pos = wire.pos;
        Ok(matches!(self.stage, Stage::Done))
    }

    pub(crate) fn finish(self) -> Option<KBytes> {
        matches!(self.stage, Stage::Done).then_some(self.output)
    }
}
