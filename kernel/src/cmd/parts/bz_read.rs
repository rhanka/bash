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
