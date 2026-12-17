//! One gzip member per encoder. The caller supplies the same immutable input
//! on every poll and checks cancellation between bounded fuel slices.
use super::def_bits::{self, Bits, Code, Stored};
use super::def_tree::{permutation, Builder, Runs};
use super::lz77::{self, Histogram, Matcher, Token};
use crate::inflate::crc32;
use crate::mem::{Budget, KBytes};

pub use super::def_bits::Error;
use Error::Field;

enum Alphabet {
    Literal,
    Distance,
    Length,
}

// One heap scratch area serves all three alphabets. Counts written to the
// dynamic header exclude trailing zeroes, including in the permuted alphabet.
struct Trees {
    builder: Builder,
    building: Alphabet,
    lit: [u8; 286],
    dist: [u8; 30],
    len: [u8; 19],
    lit_codes: [u16; 286],
    dist_codes: [u16; 30],
    len_codes: [u16; 19],
    nl: usize,
    nd: usize,
    wire: [u8; 19],
    used: usize,
}

fn trimmed(widths: &[u8]) -> Result<usize, Error> {
    Ok(1 + widths.iter().rposition(|&width| width != 0).ok_or(Field)?)
}

impl Trees {
    fn new(freq: &Histogram) -> Result<Self, Error> {
        Ok(Self {
            builder: Builder::new(&freq.literal_length, 15).ok_or(Field)?,
            building: Alphabet::Literal,
            lit: [0; 286],
            dist: [0; 30],
            len: [0; 19],
            lit_codes: [0; 286],
            dist_codes: [0; 30],
            len_codes: [0; 19],
            nl: 0,
            nd: 0,
            wire: [0; 19],
            used: 0,
        })
    }

    fn runs(&self) -> Option<core::iter::Chain<Runs<'_>, Runs<'_>>> {
        let literals = Runs::new(self.lit.get(..self.nl)?)?;
        Some(literals.chain(Runs::new(self.dist.get(..self.nd)?)?))
    }

    fn poll(&mut self, freq: &Histogram, fuel: &mut u64) -> Result<bool, Error> {
        while *fuel != 0 {
            let (widths, codes): (&mut [u8], &mut [u16]) = match self.building {
                Alphabet::Literal => (&mut self.lit, &mut self.lit_codes),
                Alphabet::Distance => (&mut self.dist, &mut self.dist_codes),
                Alphabet::Length => (&mut self.len, &mut self.len_codes),
            };
            if !self.builder.poll(fuel, widths, codes).ok_or(Field)? {
                break;
            }
            match self.building {
                Alphabet::Literal => {
                    self.nl = trimmed(&self.lit)?;
                    self.builder = Builder::new(&freq.distance, 15).ok_or(Field)?;
                    self.building = Alphabet::Distance;
                }
                Alphabet::Distance => {
                    self.nd = trimmed(&self.dist)?;
                    let mut counts = [0; 19];
                    for run in self.runs().ok_or(Field)? {
                        *counts.get_mut(usize::from(run.symbol)).ok_or(Field)? += 1;
                    }
                    self.builder = Builder::new(&counts, 7).ok_or(Field)?;
                    self.building = Alphabet::Length;
                }
                Alphabet::Length => {
                    self.used = permutation(&self.len, &mut self.wire).ok_or(Field)?;
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}
