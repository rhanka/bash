//! bzip2 block transforms. Poll with the same immutable input until completion.
//! Charge spent fuel even on error. Check should_yield between polls and drop
//! the state on cancellation or error. Only completed stages expose output.
use crate::mem::{Budget, KBytes, KVec, MemError};

pub(crate) const MAX_BLOCK: usize = 900_000;
const QUANTUM: u64 = 4096;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Invalid,
    Limit,
    Memory(MemError),
}

impl From<MemError> for Error {
    fn from(e: MemError) -> Self {
        Self::Memory(e)
    }
}

type Result<T> = core::result::Result<T, Error>;

// Stable byte buckets give both the initial rotation order and the inverse
// permutation from a first-column row to its occurrence in the last column.
struct Rows {
    order: KVec<u32>,
    counts: [u32; 256],
    at: usize,
    sum: u32,
}

impl Rows {
    fn new(budget: &Budget, len: usize) -> Result<Self> {
        if len == 0 || len > MAX_BLOCK {
            return Err(Error::Invalid);
        }
        Ok(Self {
            order: KVec::with_capacity_in(len, budget)?,
            counts: [0; 256],
            at: 0,
            sum: 0,
        })
    }

    fn step(&mut self, input: &[u8]) -> Result<bool> {
        let n = input.len();
        if n != self.order.capacity() {
            return Err(Error::Invalid);
        }
        if let Some(&byte) = input.get(self.at) {
            *self.counts.get_mut(byte as usize).ok_or(Error::Invalid)? += 1;
            self.order.try_push(0)?;
        } else if let Some(slot) = self.counts.get_mut(self.at - n) {
            let count = core::mem::replace(slot, self.sum);
            self.sum += count;
        } else {
            let i = self.at - n - self.counts.len();
            let Some(&byte) = input.get(i) else {
                return Ok(true);
            };
            let slot = self.counts.get_mut(byte as usize).ok_or(Error::Invalid)?;
            *self.order.get_mut(*slot as usize).ok_or(Error::Invalid)? = i as u32;
            *slot += 1;
        }
        self.at += 1;
        Ok(false)
    }
}

pub(crate) struct Inverse {
    rows: Rows,
    row: usize,
    output: KBytes,
}

impl Inverse {
    pub(crate) fn new(budget: &Budget, len: usize, primary: usize) -> Result<Self> {
        if primary >= len {
            return Err(Error::Invalid);
        }
        Ok(Self {
            rows: Rows::new(budget, len)?,
            row: primary,
            output: KBytes::with_capacity_in(len, budget)?,
        })
    }

    pub(crate) fn poll(&mut self, last: &[u8], fuel: &mut u64) -> Result<bool> {
        for _ in 0..(*fuel).min(QUANTUM) {
            if self.output.len() == self.output.capacity() {
                break;
            }
            *fuel -= 1;
            if self.rows.step(last)? {
                self.row = *self.rows.order.get(self.row).ok_or(Error::Invalid)? as usize;
                self.output
                    .try_push(*last.get(self.row).ok_or(Error::Invalid)?)?;
            }
        }
        Ok(self.output.len() == self.output.capacity())
    }

    pub(crate) fn finish(self) -> Option<KBytes> {
        (self.output.len() == self.output.capacity()).then_some(self.output)
    }
}
