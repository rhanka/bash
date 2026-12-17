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

fn match_codes(length: u16, distance: u16) -> Result<(Code, Code), Error> {
    Ok((
        def_bits::length(length).ok_or(Field)?,
        def_bits::distance(distance).ok_or(Field)?,
    ))
}

fn put_symbol(out: &mut Bits, symbol: u16, widths: &[u8], codes: &[u16]) -> Result<(), Error> {
    let i = usize::from(symbol);
    out.put_code(*codes.get(i).ok_or(Field)?, *widths.get(i).ok_or(Field)?)
}

impl Trees {
    // The alphabet pass is bounded by 286 + 30 symbols regardless of input.
    fn header(&self, out: &mut Bits, last: bool) -> Result<(), Error> {
        out.put(4 | u32::from(last), 3)?;
        out.put(self.nl.checked_sub(257).ok_or(Field)? as u32, 5)?;
        out.put(self.nd.checked_sub(1).ok_or(Field)? as u32, 5)?;
        out.put(self.used.checked_sub(4).ok_or(Field)? as u32, 4)?;
        for &width in self.wire.iter().take(self.used) {
            out.put(u32::from(width), 3)?;
        }
        for run in self.runs().ok_or(Field)? {
            put_symbol(out, u16::from(run.symbol), &self.len, &self.len_codes)?;
            out.put(u32::from(run.extra), run.bits)?;
        }
        Ok(())
    }

    fn token(&self, out: &mut Bits, token: Token) -> Result<(), Error> {
        match token {
            Token::Literal(byte) => put_symbol(out, u16::from(byte), &self.lit, &self.lit_codes),
            Token::Match { length, distance } => {
                let (l, d) = match_codes(length, distance)?;
                put_symbol(out, l.symbol, &self.lit, &self.lit_codes)?;
                out.put(u32::from(l.extra), l.width)?;
                put_symbol(out, d.symbol, &self.dist, &self.dist_codes)?;
                out.put(u32::from(d.extra), d.width)
            }
        }
    }
}

struct Cost {
    fixed: usize,
    dynamic: usize,
}

enum Kind {
    Stored,
    Fixed,
    Dynamic,
}

impl Cost {
    // Include BFINAL, BTYPE, the dynamic tables and end-of-block up front.
    fn new(t: &Trees) -> Result<Self, Error> {
        let mut dynamic = 3 + 14 + 3 * t.used + usize::from(*t.lit.get(256).ok_or(Field)?);
        for run in t.runs().ok_or(Field)? {
            dynamic += usize::from(*t.len.get(usize::from(run.symbol)).ok_or(Field)? + run.bits);
        }
        Ok(Self {
            fixed: 3 + usize::from(def_bits::fixed_code(256).ok_or(Field)?.1),
            dynamic,
        })
    }

    // Each block holds at most 16383 tokens, so even the worst case fits u32.
    fn add(&mut self, t: &Trees, token: Token) -> Result<(), Error> {
        let symbol = match token {
            Token::Literal(byte) => u16::from(byte),
            Token::Match { length, distance } => {
                let (l, d) = match_codes(length, distance)?;
                let extra = usize::from(l.width + d.width);
                self.fixed += extra + 5;
                self.dynamic +=
                    extra + usize::from(*t.dist.get(usize::from(d.symbol)).ok_or(Field)?);
                l.symbol
            }
        };
        self.fixed += usize::from(def_bits::fixed_code(symbol).ok_or(Field)?.1);
        self.dynamic += usize::from(*t.lit.get(usize::from(symbol)).ok_or(Field)?);
        Ok(())
    }

    fn choose(&self, offset: u8, bytes: usize, last: bool) -> Kind {
        let start = usize::from(offset);
        let end = |bits| {
            let n: usize = start + bits;
            if last {
                n.next_multiple_of(8)
            } else {
                n
            }
        };
        let fixed = end(self.fixed);
        let dynamic = end(self.dynamic);
        let stored = (start + 3).next_multiple_of(8) + 32 + bytes * 8;
        if stored <= fixed.min(dynamic) {
            Kind::Stored
        } else if fixed <= dynamic {
            Kind::Fixed
        } else {
            Kind::Dynamic
        }
    }
}

enum Phase {
    Build,
    Measure(Cost),
    Copy(Stored),
    Emit { dynamic: bool },
}

struct Block {
    trees: Trees,
    phase: Phase,
    index: usize,
}

impl Block {
    fn new(freq: &Histogram) -> Result<Self, Error> {
        Ok(Self {
            trees: Trees::new(freq)?,
            phase: Phase::Build,
            index: 0,
        })
    }

    fn poll(
        &mut self,
        out: &mut Bits,
        source: &[u8],
        last: bool,
        matcher: &Matcher,
        fuel: &mut u64,
    ) -> Result<bool, Error> {
        let (tokens, freq) = matcher.block().ok_or(Field)?;
        let t = &mut self.trees;
        while *fuel != 0 {
            match &mut self.phase {
                Phase::Build => {
                    if !t.poll(freq, fuel)? {
                        return Ok(false);
                    }
                    self.phase = Phase::Measure(Cost::new(t)?);
                }
                Phase::Measure(cost) => {
                    *fuel -= 1;
                    if let Some(&token) = tokens.get(self.index) {
                        cost.add(t, token)?;
                        self.index += 1;
                        continue;
                    }
                    self.index = 0;
                    self.phase = match cost.choose(out.offset(), source.len(), last) {
                        Kind::Stored => Phase::Copy(Stored::new(last)),
                        Kind::Fixed => {
                            out.fixed_start(last)?;
                            Phase::Emit { dynamic: false }
                        }
                        Kind::Dynamic => {
                            t.header(out, last)?;
                            Phase::Emit { dynamic: true }
                        }
                    };
                }
                Phase::Copy(stored) => return stored.poll(out, source, fuel),
                Phase::Emit { dynamic } => {
                    *fuel -= 1;
                    let Some(&token) = tokens.get(self.index) else {
                        if *dynamic {
                            put_symbol(out, 256, &t.lit, &t.lit_codes)?;
                        } else {
                            out.fixed_symbol(256)?;
                        }
                        return Ok(true);
                    };
                    if *dynamic {
                        t.token(out, token)?;
                    } else {
                        match token {
                            Token::Literal(b) => out.fixed_symbol(u16::from(b))?,
                            Token::Match { length, distance } => {
                                out.fixed_match(length, distance)?
                            }
                        }
                    }
                    self.index += 1;
                }
            }
        }
        Ok(false)
    }
}

fn matcher_error(e: lz77::Error) -> Error {
    match e {
        lz77::Error::Memory(m) => Error::Memory(m),
        _ => Field,
    }
}

enum Stage {
    Start,
    Match,
    Emit,
    Checksum { last: bool },
    Done,
    Failed,
}

/// Keep this state in the caller's charged frame. Only a complete member can
/// leave the frame. Dropping an unfinished encoder releases the entire charge.
pub struct Encoder {
    matcher: Matcher,
    out: Bits,
    stage: Stage,
    block: Option<Block>,
    size: Option<usize>,
    start: usize,
    end: usize,
    crc: u32,
}

impl Encoder {
    pub fn new(budget: &Budget, level: u8, output_cap: u64) -> Result<Self, Error> {
        let cap = output_cap.min(usize::MAX as u64) as usize;
        let mut out = Bits::new(budget, cap);
        let xfl = match level {
            1 => 4,
            9 => 2,
            _ => 0,
        };
        out.put(0x0008_8b1f, 32)?;
        out.put(0, 32)?;
        out.put(0x0300 | xfl, 16)?;
        Ok(Self {
            matcher: Matcher::new(level, budget).map_err(matcher_error)?,
            out,
            stage: Stage::Start,
            block: None,
            size: None,
            start: 0,
            end: 0,
            crc: 0,
        })
    }

    /// False requests another poll, even when the caller has fuel left.
    /// Account for work on failure as well as on success.
    pub fn poll(&mut self, input: &[u8], fuel: &mut u64) -> Result<bool, Error> {
        let allowance = (*fuel).min(4096);
        let mut left = allowance;
        let result = self.advance(input, &mut left);
        *fuel -= allowance - left;
        if result.is_err() {
            self.stage = Stage::Failed;
        }
        result
    }

    fn advance(&mut self, input: &[u8], fuel: &mut u64) -> Result<bool, Error> {
        if *self.size.get_or_insert(input.len()) != input.len() {
            return Err(Field);
        }
        loop {
            match self.stage {
                Stage::Done => return Ok(true),
                Stage::Failed => return Err(Field),
                _ if *fuel == 0 => return Ok(false),
                Stage::Start => {
                    *fuel -= 1;
                    self.matcher.start_tokens(input.len()).map_err(matcher_error)?;
                    self.stage = Stage::Match;
                }
                Stage::Match => {
                    if !self.matcher.poll(input, fuel).map_err(matcher_error)? {
                        return Ok(false);
                    }
                    self.end = self.matcher.block_end();
                    self.block = Some(Block::new(self.matcher.block().ok_or(Field)?.1)?);
                    self.stage = Stage::Emit;
                }
                Stage::Emit => {
                    let source = input.get(self.start..self.end).ok_or(Field)?;
                    let last = self.matcher.final_block(input.len());
                    let block = self.block.as_mut().ok_or(Field)?;
                    if !block.poll(&mut self.out, source, last, &self.matcher, fuel)? {
                        return Ok(false);
                    }
                    self.block = None;
                    self.stage = Stage::Checksum { last };
                }
                Stage::Checksum { last } => {
                    let n = (self.end - self.start).min(*fuel as usize);
                    let next = self.start + n;
                    *fuel -= n as u64;
                    self.crc = crc32(self.crc, input.get(self.start..next).ok_or(Field)?);
                    self.start = next;
                    if next != self.end {
                        continue;
                    }
                    if last {
                        self.out.align()?;
                        self.out.put(self.crc, 32)?;
                        self.out.put(next as u32, 32)?;
                        self.stage = Stage::Done;
                    } else {
                        self.stage = Stage::Start;
                    }
                }
            }
        }
    }

    pub fn into_output(self) -> Option<KBytes> {
        if matches!(self.stage, Stage::Done) {
            self.out.finish().ok()
        } else {
            None
        }
    }
}
