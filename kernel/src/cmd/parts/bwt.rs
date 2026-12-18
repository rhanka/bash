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

enum Phase {
    Bytes,
    Rank,
    Scatter,
    Emit,
}

pub(crate) struct Forward {
    rows: Rows,
    rank: KVec<u32>,
    scratch: KVec<u32>,
    next: KVec<u32>,
    phase: Phase,
    at: usize,
    width: usize,
    previous: Option<(u32, u32)>,
    start: u32,
    classes: usize,
    last: KBytes,
}

impl Forward {
    pub(crate) fn new(budget: &Budget, len: usize) -> Result<Self> {
        Ok(Self {
            rows: Rows::new(budget, len)?,
            rank: KVec::with_capacity_in(len, budget)?,
            scratch: KVec::with_capacity_in(len, budget)?,
            next: KVec::with_capacity_in(len, budget)?,
            phase: Phase::Bytes,
            at: 0,
            width: 0,
            previous: None,
            start: 0,
            classes: 0,
            last: KBytes::with_capacity_in(len, budget)?,
        })
    }

    #[inline(never)]
    pub(crate) fn poll(&mut self, input: &[u8], fuel: &mut u64) -> Result<bool> {
        let n = input.len();
        if n != self.last.capacity() {
            return Err(Error::Invalid);
        }
        for _ in 0..(*fuel).min(QUANTUM) {
            if self.last.len() == n {
                break;
            }
            *fuel -= 1;
            match self.phase {
                Phase::Bytes => {
                    if self.rank.len() < n {
                        self.rank.try_push(0)?;
                        self.scratch.try_push(0)?;
                        self.next.try_push(0)?;
                    }
                    if self.rows.step(input)? {
                        self.phase = Phase::Rank;
                    }
                    continue;
                }
                Phase::Rank => self.assign(input, self.position()?)?,
                Phase::Scatter => {
                    // The second half is already ordered. Stable placement by
                    // first-half rank now sorts twice as many cyclic bytes.
                    let pos = self.position()?;
                    let first = if pos < self.width { pos + n } else { pos } - self.width;
                    let key = *self.rank.get(first).ok_or(Error::Invalid)?;
                    let slot = self.next.get_mut(key as usize).ok_or(Error::Invalid)?;
                    *self.scratch.get_mut(*slot as usize).ok_or(Error::Invalid)? = first as u32;
                    *slot += 1;
                    if self.at + 1 == n {
                        core::mem::swap(&mut self.rows.order, &mut self.scratch);
                        self.phase = Phase::Rank;
                    }
                }
                Phase::Emit => {
                    let pos = self.position()?;
                    let prev = if pos == 0 { n } else { pos } - 1;
                    self.last
                        .try_push(*input.get(prev).ok_or(Error::Invalid)?)?;
                }
            }
            self.at += 1;
            if self.at == n {
                self.at = 0;
            }
        }
        Ok(self.last.len() == n)
    }

    fn position(&self) -> Result<usize> {
        Ok(*self.rows.order.get(self.at).ok_or(Error::Invalid)? as usize)
    }

    fn assign(&mut self, input: &[u8], pos: usize) -> Result<()> {
        let n = input.len();
        let key = if self.width == 0 {
            (u32::from(*input.get(pos).ok_or(Error::Invalid)?), 0)
        } else {
            let mut second = pos + self.width;
            if second >= n {
                second -= n;
            }
            (
                *self.rank.get(pos).ok_or(Error::Invalid)?,
                *self.rank.get(second).ok_or(Error::Invalid)?,
            )
        };
        // The rank is the bucket's first row, so each new class also
        // initializes its own placement cursor for the next counting pass.
        if self.previous != Some(key) {
            self.previous = Some(key);
            self.classes += 1;
            self.start = self.at as u32;
            *self.next.get_mut(self.at).ok_or(Error::Invalid)? = self.start;
        }
        *self.scratch.get_mut(pos).ok_or(Error::Invalid)? = self.start;
        if self.at + 1 == n {
            core::mem::swap(&mut self.rank, &mut self.scratch);
            self.width = (self.width * 2).max(1);
            self.phase = if self.width >= n || self.classes == n {
                Phase::Emit
            } else {
                Phase::Scatter
            };
            self.classes = 0;
            self.previous = None;
        }
        Ok(())
    }

    /// For equal periodic rotations use the first equivalent row.
    pub(crate) fn finish(self) -> Option<(KBytes, usize)> {
        let primary = *self.rank.first()? as usize;
        (self.last.len() == self.last.capacity()).then_some((self.last, primary))
    }
}

/// Produce one block from the remaining source. The returned input count is
/// also the exact prefix to checksum. Never split a four-byte marker from its count.
pub(crate) struct RunEncoder {
    output: KBytes,
    len: usize,
    at: usize,
    run: u8,
    byte: u8,
    done: bool,
}

impl RunEncoder {
    pub(crate) fn new(budget: &Budget, len: usize, block_cap: usize) -> Result<Self> {
        if block_cap == 0 || block_cap > MAX_BLOCK {
            return Err(Error::Invalid);
        }
        let capacity = block_cap.min(len.saturating_add(len / 4));
        Ok(Self {
            output: KBytes::with_capacity_in(capacity, budget)?,
            len,
            at: 0,
            run: 0,
            byte: 0,
            done: len == 0,
        })
    }

    pub(crate) fn poll(&mut self, source: &[u8], fuel: &mut u64) -> Result<bool> {
        if source.len() != self.len {
            return Err(Error::Invalid);
        }
        for _ in 0..(*fuel).min(QUANTUM) {
            if self.done {
                break;
            }
            *fuel -= 1;
            let byte = *source.get(self.at).ok_or(Error::Invalid)?;
            if byte != self.byte || self.run == 255 {
                self.byte = byte;
                self.run = 0;
            }
            if self.run >= 4 {
                *self.output.last_mut().ok_or(Error::Invalid)? = self.run - 3;
            } else {
                let room = self.output.capacity() - self.output.len();
                if room == 0 || (room == 1 && self.run == 3) {
                    self.done = true;
                    break;
                }
                self.output.try_push(byte)?;
                if self.run == 3 {
                    self.output.try_push(0)?;
                }
            }
            self.run += 1;
            self.at += 1;
            self.done = self.at == self.len;
        }
        Ok(self.done)
    }

    pub(crate) fn finish(self) -> Option<(KBytes, usize)> {
        self.done.then_some((self.output, self.at))
    }
}

/// Validate and size the entire block before reserving its exact expansion.
/// The second pass emits at most one byte per tick, including repeated bytes.
pub(crate) struct RunDecoder {
    output: KBytes,
    len: usize,
    cap: u64,
    at: usize,
    total: usize,
    byte: u8,
    copies: usize,
    writing: bool,
}

impl RunDecoder {
    pub(crate) fn new(budget: &Budget, len: usize, cap: u64) -> Result<Self> {
        if len == 0 || len > MAX_BLOCK {
            return Err(Error::Invalid);
        }
        Ok(Self {
            output: KBytes::new_in(budget),
            len,
            cap,
            at: 0,
            total: 0,
            byte: 0,
            copies: 0,
            writing: false,
        })
    }

    fn read_run(&mut self, input: &[u8]) -> Result<usize> {
        self.byte = *input.get(self.at).ok_or(Error::Invalid)?;
        let mut n = 1;
        self.at += 1;
        while n < 4 && input.get(self.at) == Some(&self.byte) {
            n += 1;
            self.at += 1;
        }
        if n == 4 {
            n += *input.get(self.at).ok_or(Error::Invalid)? as usize;
            self.at += 1;
        }
        Ok(n)
    }

    pub(crate) fn poll(&mut self, input: &[u8], fuel: &mut u64) -> Result<bool> {
        if input.len() != self.len {
            return Err(Error::Invalid);
        }
        for _ in 0..(*fuel).min(QUANTUM) {
            if self.at == self.len && self.copies == 0 {
                break;
            }
            *fuel -= 1;
            if !self.writing {
                self.total += self.read_run(input)?;
                if self.total as u64 > self.cap {
                    return Err(Error::Limit);
                }
                if self.at == self.len {
                    self.output.try_reserve_exact(self.total)?;
                    self.writing = true;
                    self.at = 0;
                }
            } else {
                if self.copies == 0 {
                    self.copies = self.read_run(input)?;
                }
                if self.output.len() >= self.total {
                    return Err(Error::Invalid);
                }
                self.output.try_push(self.byte)?;
                self.copies -= 1;
            }
        }
        Ok(self.writing && self.output.len() == self.total)
    }

    pub(crate) fn finish(self) -> Option<KBytes> {
        (self.writing && self.output.len() == self.total).then_some(self.output)
    }
}
