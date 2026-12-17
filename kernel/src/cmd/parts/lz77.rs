//! Bounded LZ77 tokenization for DEFLATE. Blocks share the previous 32 KiB.

use crate::mem::{Budget, KVec, MemError, MemResult};

const WINDOW: usize = 1 << 15;
const MASK: usize = WINDOW - 1;
const MAX_MATCH: u16 = 258;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Token {
    Literal(u8),
    Match { length: u16, distance: u16 },
}

pub(crate) struct Histogram {
    pub(crate) literal_length: [u32; 286],
    pub(crate) distance: [u32; 30],
}

impl Histogram {
    fn empty_block() -> Self {
        let mut literal_length = [0; 286];
        literal_length[256] = 1;
        Self { literal_length, distance: [0; 30] }
    }

    fn count(&mut self, token: Token) {
        let symbol = match token {
            Token::Literal(byte) => usize::from(byte),
            Token::Match { length, distance } => {
                let offset = usize::from(distance) - 1;
                let symbol = if offset < 4 { offset } else { slot(offset, 1) };
                if let Some(count) = self.distance.get_mut(symbol) {
                    *count += 1;
                }
                match length {
                    MAX_MATCH => 285,
                    3..=10 => usize::from(length) + 254,
                    _ => slot(usize::from(length) - 3, 2) + 257,
                }
            }
        };
        if let Some(count) = self.literal_length.get_mut(symbol) {
            *count += 1;
        }
    }
}

// RFC 1951 groups lengths in fours and distances in pairs, doubling the
// range of each code at every new extra-bit width.
fn slot(offset: usize, group_bits: u32) -> usize {
    let high = offset.ilog2();
    let group = offset >> (high - group_bits);
    ((high as usize - group_bits as usize) << group_bits) + group
}

struct Window {
    heads: KVec<usize>,
    links: KVec<u16>,
}

impl Window {
    fn new(budget: &Budget) -> MemResult<Self> {
        Ok(Self {
            heads: KVec::with_capacity_in(WINDOW, budget)?,
            links: KVec::with_capacity_in(WINDOW, budget)?,
        })
    }

    fn initialize(&mut self, fuel: &mut u64) -> MemResult<bool> {
        let remaining = WINDOW - self.heads.len();
        let count = (*fuel).min(remaining as u64) as usize;
        *fuel -= count as u64;
        self.heads.try_resize(self.heads.len() + count, 0)?;
        self.links.try_resize(self.links.len() + count, 0)?;
        Ok(count == remaining)
    }

    fn insert(&mut self, input: &[u8], at: usize) -> Option<usize> {
        // The first input position doubles as the empty chain marker.
        if at == 0 {
            return None;
        }
        let &[a, b, c, ..] = input.get(at..)? else {
            return None;
        };
        let hash = ((usize::from(a) << 10) ^ (usize::from(b) << 5) ^ usize::from(c)) & MASK;
        let head = self.heads.as_mut_slice().get_mut(hash)?;
        let link = self.links.as_mut_slice().get_mut(at & MASK)?;
        let previous = core::mem::replace(head, at);
        let distance = at - previous;
        let valid = previous != 0 && distance <= WINDOW;
        *link = if valid { distance as u16 } else { 0 };
        valid.then_some(previous)
    }

    fn previous(&self, at: usize, candidate: usize) -> Option<usize> {
        // Inserting at `at` has already overwritten the oldest slot.
        if at - candidate == WINDOW {
            return None;
        }
        let step = *self.links.as_slice().get(candidate & MASK)?;
        let older = candidate - usize::from(step);
        (step != 0 && at - older <= WINDOW).then_some(older)
    }
}

#[derive(Clone, Copy)]
struct Policy {
    probes: u16,
    nice: u16,
    fast_insert: u16,
}

const LEVELS: [Policy; 9] = [
    Policy { probes: 4, nice: 8, fast_insert: 4 },
    Policy { probes: 8, nice: 16, fast_insert: 5 },
    Policy { probes: 32, nice: 32, fast_insert: 6 },
    Policy { probes: 16, nice: 16, fast_insert: 0 },
    Policy { probes: 32, nice: 32, fast_insert: 0 },
    Policy { probes: 128, nice: 128, fast_insert: 0 },
    Policy { probes: 256, nice: 128, fast_insert: 0 },
    Policy { probes: 1024, nice: MAX_MATCH, fast_insert: 0 },
    Policy { probes: 4096, nice: MAX_MATCH, fast_insert: 0 },
];
