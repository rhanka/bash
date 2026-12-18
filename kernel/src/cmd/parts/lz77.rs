//! Bounded LZ77 tokenization for DEFLATE. Blocks share the previous 32 KiB.

use crate::mem::{Budget, KBytes, KVec, MemError, MemResult};

const WINDOW: usize = 1 << 15;
const MASK: usize = WINDOW - 1;
const MAX_MATCH: u16 = 258;
// Reserve lookahead for a full match, the next triple and one lazy step.
const MAX_DIST: usize = WINDOW - (MAX_MATCH as usize + 3 + 1);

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
    // Two bytes per backward distance, sharing the byte buffer allocation and drop paths.
    links: KBytes,
}

impl Window {
    fn new(budget: &Budget) -> MemResult<Self> {
        Ok(Self {
            heads: KVec::with_capacity_in(WINDOW, budget)?,
            links: KBytes::with_capacity_in(2 * WINDOW, budget)?,
        })
    }

    fn initialize(&mut self, fuel: &mut u64) -> MemResult<bool> {
        let remaining = WINDOW - self.heads.len();
        let count = (*fuel).min(remaining as u64) as usize;
        *fuel -= count as u64;
        self.heads.try_resize(self.heads.len() + count, 0)?;
        self.links.try_resize(self.links.len() + 2 * count, 0)?;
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
        let link = self.links.as_chunks_mut::<2>().0.get_mut(at & MASK)?;
        let previous = core::mem::replace(head, at);
        let distance = at - previous;
        let valid = previous != 0 && distance <= MAX_DIST;
        *link = if valid { (distance as u16).to_le_bytes() } else { [0; 2] };
        valid.then_some(previous)
    }

    fn previous(&self, at: usize, candidate: usize) -> Option<usize> {
        // Only the head can match at exactly MAX_DIST.
        let link = self.links.as_chunks::<2>().0.get(candidate & MASK)?;
        let step = u16::from_le_bytes(*link);
        let older = candidate - usize::from(step);
        (step != 0 && at - older < MAX_DIST).then_some(older)
    }
}

#[derive(Clone, Copy)]
struct Policy {
    probes: u16,
    nice: u16,
    // Greedy levels (good == 0) use the cutoff for interior insertion.
    // Lazy levels use it to stop looking ahead.
    cutoff: u16,
    good: u16,
}

const LEVELS: [Policy; 9] = [
    Policy { probes: 4, nice: 8, cutoff: 4, good: 0 },
    Policy { probes: 8, nice: 16, cutoff: 5, good: 0 },
    Policy { probes: 32, nice: 32, cutoff: 6, good: 0 },
    Policy { probes: 16, nice: 16, cutoff: 4, good: 4 },
    Policy { probes: 32, nice: 32, cutoff: 16, good: 8 },
    Policy { probes: 128, nice: 128, cutoff: 16, good: 8 },
    Policy { probes: 256, nice: 128, cutoff: 32, good: 8 },
    Policy { probes: 1024, nice: MAX_MATCH, cutoff: 128, good: 32 },
    Policy { probes: 4096, nice: MAX_MATCH, cutoff: MAX_MATCH, good: 32 },
];

#[derive(Clone, Copy, Default)]
struct Match {
    length: u16,
    distance: u16,
}

struct Search {
    candidate: Option<usize>,
    compared: Option<u16>,
    best: Match,
    probes: u16,
    limit: u16,
}

impl Search {
    fn step(&mut self, window: &Window, input: &[u8], at: usize, nice: u16) {
        let Some(candidate) = self.candidate else { return };
        let Some(compared) = self.compared else {
            self.probes -= 1;
            self.compared = Some(0);
            return;
        };
        let offset = usize::from(compared);
        let equal = input.get(at + offset) == input.get(candidate + offset);
        let length = compared + u16::from(equal);
        if equal && length < self.limit {
            self.compared = Some(length);
            return;
        }
        // The chain visits nearer candidates first, so keep the first tie.
        if length >= 3 && length > self.best.length {
            self.best = Match { length, distance: (at - candidate) as u16 };
        }
        self.candidate = if self.probes == 0 || length >= nice.min(self.limit) {
            None
        } else {
            window.previous(at, candidate)
        };
        self.compared = None;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    InvalidLevel,
    InvalidBlock,
    Memory(MemError),
}

impl From<MemError> for Error {
    fn from(error: MemError) -> Self {
        Self::Memory(error)
    }
}

pub(crate) struct Matcher {
    window: Window,
    policy: Policy,
    tokens: KVec<Token>,
    token_limit: usize,
    histogram: Histogram,
    cursor: usize,
    end: usize,
    skip_until: usize,
    search: Option<Search>,
    pending: Option<Match>,
}

impl Matcher {
    pub(crate) fn new(level: u8, budget: &Budget) -> Result<Self, Error> {
        let index = level.checked_sub(1).ok_or(Error::InvalidLevel)?;
        let policy = *LEVELS.get(usize::from(index)).ok_or(Error::InvalidLevel)?;
        Ok(Self {
            window: Window::new(budget)?,
            policy,
            tokens: KVec::new_in(budget),
            token_limit: usize::MAX,
            histogram: Histogram::empty_block(),
            cursor: 0,
            end: 0,
            skip_until: 0,
            search: None,
            pending: None,
        })
    }

    /// Start the next contiguous block with an exclusive end offset.
    /// Reserve the worst case before polling so emission cannot resize the buffer.
    pub(crate) fn start_block(&mut self, end: usize) -> Result<(), Error> {
        if end.saturating_sub(self.cursor) > u16::MAX as usize {
            return Err(Error::InvalidBlock);
        }
        self.begin(end, usize::MAX)
    }

    /// The default zlib literal buffer has 16 Ki slots, with one held back.
    /// Search through the full input so a match can cross any byte boundary.
    pub(crate) fn start_tokens(&mut self, end: usize) -> Result<(), Error> {
        self.begin(end, (1 << 14) - 1)
    }

    fn begin(&mut self, end: usize, token_limit: usize) -> Result<(), Error> {
        if self.cursor != self.end || end < self.cursor {
            return Err(Error::InvalidBlock);
        }
        let count = token_limit.min(end - self.cursor);
        self.tokens.try_reserve_exact(count.saturating_sub(self.tokens.len()))?;
        self.token_limit = token_limit;
        self.tokens.clear();
        self.histogram = Histogram::empty_block();
        self.end = end;
        Ok(())
    }

    pub(crate) fn block_end(&self) -> usize {
        self.end
    }

    // Lazy matching drains its final pending literal after the flush check.
    // Otherwise a full buffer at EOF still precedes an empty final block.
    pub(crate) fn final_block(&self, size: usize) -> bool {
        let lazy_literal = self.policy.good != 0
            && matches!(self.tokens.as_slice().last(), Some(Token::Literal(_)));
        self.end == size && (self.tokens.len() < self.token_limit || lazy_literal)
    }

    pub(crate) fn block(&self) -> Option<(&[Token], &Histogram)> {
        (self.cursor == self.end).then_some((self.tokens.as_slice(), &self.histogram))
    }

    /// Resume against the same immutable input. A false result requests more fuel.
    /// The caller can cancel by dropping the matcher, releasing its charged storage.
    pub(crate) fn poll(&mut self, input: &[u8], fuel: &mut u64) -> Result<bool, Error> {
        if self.end > input.len() {
            return Err(Error::InvalidBlock);
        }
        if self.cursor == self.end {
            return Ok(true);
        }
        if !self.window.initialize(fuel)? {
            return Ok(false);
        }
        while self.cursor < self.end && *fuel > 0 {
            *fuel -= 1;
            if self.cursor < self.skip_until {
                self.window.insert(input, self.cursor);
                self.cursor += 1;
            } else if let Some(search) = &mut self.search {
                search.step(&self.window, input, self.cursor, self.policy.nice);
                if search.candidate.is_none() {
                    let best = search.best;
                    self.finish_search(input, best)?;
                }
            } else {
                let limit = (self.end - self.cursor).min(usize::from(MAX_MATCH)) as u16;
                let previous = self.window.insert(input, self.cursor);
                self.search = Some(Search {
                    candidate: previous.filter(|_| limit >= 3),
                    compared: None,
                    best: Match::default(),
                    // Only the lookahead after a good match gets a shorter chain.
                    probes: if self.pending.is_some_and(|m| m.length >= self.policy.good) {
                        self.policy.probes / 4
                    } else {
                        self.policy.probes
                    },
                    limit,
                });
            }
        }
        Ok(self.cursor == self.end)
    }
}

impl Matcher {
    fn finish_search(&mut self, input: &[u8], best: Match) -> Result<(), Error> {
        let at = self.cursor;
        let pending = self.pending.take();
        if pending.is_some_and(|m| best.length > m.length) {
            // Retain the completed search if this literal fills the block.
            return self.emit_literal(input, at - 1);
        }
        self.search = None;
        self.cursor += 1;
        if let Some(previous) = pending {
            return self.emit_match(at - 1, previous);
        }
        // Lazy levels discard distant triples after searching for longer matches.
        let too_far = self.policy.good != 0 && best.length == 3 && best.distance > 4096;
        if best.length == 0 || too_far {
            return self.emit_literal(input, at);
        }
        let next_limit = (self.end - self.cursor).min(usize::from(MAX_MATCH));
        if self.policy.good != 0 && best.length < self.policy.cutoff
            && usize::from(best.length) < next_limit
        {
            self.pending = Some(best);
            return Ok(());
        }
        self.emit_match(at, best)
    }

    fn emit_literal(&mut self, input: &[u8], at: usize) -> Result<(), Error> {
        let byte = *input.get(at).ok_or(Error::InvalidBlock)?;
        self.emit(Token::Literal(byte))
    }

    fn emit_match(&mut self, at: usize, found: Match) -> Result<(), Error> {
        self.skip_until = at + usize::from(found.length);
        // Greedy levels index the interior of short matches only.
        if self.policy.good == 0 && found.length > self.policy.cutoff {
            self.cursor = self.skip_until;
        }
        self.emit(Token::Match { length: found.length, distance: found.distance })
    }

    fn emit(&mut self, token: Token) -> Result<(), Error> {
        self.tokens.try_push(token)?;
        self.histogram.count(token);
        if self.tokens.len() == self.token_limit {
            self.end = self.cursor.max(self.skip_until);
        }
        Ok(())
    }
}
