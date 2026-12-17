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
