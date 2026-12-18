//! BZh9 output for tar. All stages consume fuel against one immutable source.
use super::bwt::{Error, Forward, RunEncoder, MAX_BLOCK};
use super::bz_bits::{fold_crc, mtf_rank, BitWriter, Crc, SymbolMap, WriteError};
use crate::mem::{Budget, KBytes, KVec};

type Result<T> = core::result::Result<T, Error>;

impl From<WriteError> for Error {
    fn from(error: WriteError) -> Self {
        match error {
            WriteError::Field => Self::Invalid,
            WriteError::Limit => Self::Limit,
            WriteError::Memory(e) => Self::Memory(e),
        }
    }
}

// Count symbols before writing the selectors. A run never produces more
// symbols than bytes, and the final extra slot holds EOB.
struct Ranks {
    last: KBytes,
    map: SymbolMap,
    alphabet: [u8; 256],
    used: usize,
    at: usize,
    zeros: usize,
    symbols: KVec<u16>,
}

impl Ranks {
    fn new(budget: &Budget, last: KBytes) -> Result<Self> {
        Ok(Self {
            symbols: KVec::with_capacity_in(last.len() + 1, budget)?,
            last,
            map: SymbolMap::default(),
            alphabet: [0; 256],
            used: 0,
            at: 0,
            zeros: 0,
        })
    }

    // RUNA and RUNB are little-endian digits with weights 1 and 2.
    // A block of at most 900000 bytes needs at most 19 digits per run.
    fn flush(&mut self) -> Result<()> {
        while self.zeros != 0 {
            self.zeros -= 1;
            self.symbols.try_push((self.zeros & 1) as u16)?;
            self.zeros >>= 1;
        }
        Ok(())
    }

    #[inline(never)]
    fn poll(&mut self, fuel: &mut u64) -> Result<bool> {
        while *fuel != 0 {
            *fuel -= 1;
            let byte = self.last.get(self.at).copied();
            self.at += 1;
            if self.used == 0 {
                if let Some(b) = byte {
                    self.map.include(b);
                } else {
                    self.used = self
                        .map
                        .alphabet(&mut self.alphabet)
                        .ok_or(Error::Invalid)?
                        .len();
                    self.at = 0;
                }
                continue;
            }
            let Some(b) = byte else {
                self.flush()?;
                self.symbols.try_push(self.used as u16 + 1)?;
                return Ok(true);
            };
            let list = self.alphabet.get_mut(..self.used).ok_or(Error::Invalid)?;
            let rank = mtf_rank(list, b).ok_or(Error::Invalid)?;
            if rank == 0 {
                self.zeros += 1;
            } else {
                self.flush()?;
                self.symbols.try_push(rank as u16 + 1)?;
            }
        }
        Ok(false)
    }
}

// Both groups use the same complete canonical tree. With n symbols,
// 2^width - n leaves can be one bit shorter. Putting those first gives
// RUNA and RUNB the cheapest codes and needs only one length change.
struct Groups {
    symbols: KVec<u16>,
    selectors: usize,
    lengths: u32,
    count: u32,
    short: u32,
    width: u8,
    at: usize,
}

impl Groups {
    #[inline(never)]
    fn start(bits: &mut BitWriter, ranks: Ranks, primary: usize, crc: u32) -> Result<Self> {
        bits.put(0x3141_5926, 32)?;
        bits.put(0x5359, 16)?;
        bits.put(crc, 32)?;
        bits.put(primary as u32, 25)?; // zero randomization bit, 24-bit row
        ranks.map.put(bits)?;
        bits.put(2, 3)?;
        let selectors = ranks.symbols.len().div_ceil(50);
        bits.put(selectors as u32, 15)?;
        let count = ranks.used as u32 + 2;
        let width = (u32::BITS - (count - 1).leading_zeros()) as u8;
        Ok(Self {
            symbols: ranks.symbols,
            selectors,
            lengths: 0,
            count,
            short: (1 << width) - count,
            width,
            at: 0,
        })
    }

    #[inline(never)]
    fn poll(&mut self, bits: &mut BitWriter, fuel: &mut u64) -> Result<bool> {
        while *fuel != 0 {
            *fuel -= 1;
            if self.selectors != 0 {
                // Unary MTF index zero selects the first table every time.
                let n = self.selectors.min(32);
                bits.put(0, n as u8)?;
                self.selectors -= n;
            } else if self.lengths < 2 * self.count {
                let symbol = self.lengths % self.count;
                if symbol == 0 {
                    bits.put(u32::from(self.width) - u32::from(self.short != 0), 5)?;
                } else if symbol == self.short {
                    bits.put(2, 2)?; // 10 increments the current length
                }
                bits.put(0, 1)?;
                self.lengths += 1;
            } else {
                let symbol = u32::from(*self.symbols.get(self.at).ok_or(Error::Invalid)?);
                if symbol < self.short {
                    bits.put(symbol, self.width - 1)?;
                } else {
                    bits.put(symbol + self.short, self.width)?;
                }
                self.at += 1;
                if self.at == self.symbols.len() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

enum Stage {
    Next,
    Runs(RunEncoder),
    Checksum(KBytes, Crc, usize),
    Sort(KBytes, Forward),
    Rank(Ranks, usize),
    Emit(Groups),
    Done,
    Failed,
}

pub(crate) struct Encoder {
    budget: Budget,
    len: usize,
    at: usize,
    bits: BitWriter,
    crc: u32,
    combined: u32,
    stage: Stage,
}

impl Encoder {
    /// Preflight the archive length before starting. The output cap includes
    /// framing and padding, even for an empty stream.
    pub(crate) fn new(budget: &Budget, len: usize, output_cap: usize) -> Self {
        Self {
            budget: budget.clone(),
            len,
            at: 0,
            bits: BitWriter::new(budget, output_cap),
            crc: 0,
            combined: 0,
            stage: Stage::Next,
        }
    }

    /// Charge spent fuel on every path and check should_yield between polls.
    /// Drop on cancellation. Errors are terminal and cannot expose a prefix.
    #[inline(never)]
    pub(crate) fn poll(&mut self, input: &[u8], fuel: &mut u64) -> Result<bool> {
        if input.len() != self.len || matches!(self.stage, Stage::Failed) {
            self.stage = Stage::Failed;
            return Err(Error::Invalid);
        }
        let quota = (*fuel).min(4096);
        let mut left = quota;
        while left != 0 && !matches!(self.stage, Stage::Done) {
            let stage = core::mem::replace(&mut self.stage, Stage::Failed);
            let before = left;
            let next = self.advance(stage, input, &mut left);
            *fuel -= before - left;
            self.stage = next?;
        }
        Ok(matches!(self.stage, Stage::Done))
    }

    fn advance(&mut self, stage: Stage, input: &[u8], fuel: &mut u64) -> Result<Stage> {
        let rest = input.get(self.at..).ok_or(Error::Invalid)?;
        Ok(match stage {
            Stage::Next => {
                *fuel -= 1;
                if self.at == 0 {
                    self.bits.put(u32::from_be_bytes(*b"BZh9"), 32)?;
                }
                if rest.is_empty() {
                    self.bits.put(0x1772_4538, 32)?;
                    self.bits.put(0x5090, 16)?;
                    self.bits.put(self.combined, 32)?;
                    self.bits.finish()?;
                    Stage::Done
                } else {
                    Stage::Runs(RunEncoder::new(&self.budget, rest.len(), MAX_BLOCK)?)
                }
            }
            Stage::Runs(mut encoder) => {
                if !encoder.poll(rest, fuel)? {
                    return Ok(Stage::Runs(encoder));
                }
                let (runs, consumed) = encoder.finish().ok_or(Error::Invalid)?;
                Stage::Checksum(runs, Crc::new(), self.at + consumed)
            }
            Stage::Checksum(runs, mut crc, end) => {
                while self.at < end && *fuel != 0 {
                    *fuel -= 1;
                    crc.update(*input.get(self.at).ok_or(Error::Invalid)?);
                    self.at += 1;
                }
                if self.at < end {
                    return Ok(Stage::Checksum(runs, crc, end));
                }
                self.crc = crc.finish();
                self.combined = fold_crc(self.combined, self.crc);
                let sort = Forward::new(&self.budget, runs.len())?;
                Stage::Sort(runs, sort)
            }
            Stage::Sort(runs, mut sort) => {
                if !sort.poll(&runs, fuel)? {
                    return Ok(Stage::Sort(runs, sort));
                }
                let (last, primary) = sort.finish().ok_or(Error::Invalid)?;
                Stage::Rank(Ranks::new(&self.budget, last)?, primary)
            }
            Stage::Rank(mut ranks, primary) => {
                if !ranks.poll(fuel)? {
                    return Ok(Stage::Rank(ranks, primary));
                }
                Stage::Emit(Groups::start(&mut self.bits, ranks, primary, self.crc)?)
            }
            Stage::Emit(mut groups) => {
                if !groups.poll(&mut self.bits, fuel)? {
                    return Ok(Stage::Emit(groups));
                }
                Stage::Next
            }
            Stage::Done | Stage::Failed => return Err(Error::Invalid),
        })
    }

    pub(crate) fn finish(self) -> Option<KBytes> {
        if matches!(self.stage, Stage::Done) {
            self.bits.into_bytes()
        } else {
            None
        }
    }
}
