use sentropic_bash_kernel::{base64, mem};
use mem::{Budget, LimitId};

#[path = "../src/cmd/parts/lz77.rs"]
mod lz77;
use lz77::{Matcher, Token};

const CASE: &str = include_str!("../../test/cases/l16a1-s14/33-lazy.case.json");
const SNAP: &str = include_str!("../../test/cases/l16a1-s14/33-lazy.snap.json");
type TestResult = Result<(), Box<dyn std::error::Error>>;

struct Bits<'a> {
    bytes: &'a [u8],
    bit: usize,
}

impl Bits<'_> {
    fn read(&mut self, count: u32) -> Option<u16> {
        let mut value = 0;
        for i in 0..count {
            value |= u16::from((*self.bytes.get(self.bit / 8)? >> (self.bit % 8)) & 1) << i;
            self.bit += 1;
        }
        Some(value)
    }

    fn fixed_symbol(&mut self) -> Option<u16> {
        let mut code = 0;
        for width in 1..=9 {
            code = (code << 1) | self.read(1)?;
            match (width, code) {
                (7, 0..=23) => return Some(code + 256),
                (8, 48..=191) => return Some(code - 48),
                (8, 192..=199) => return Some(code + 88),
                (9, 400..=511) => return Some(code - 256),
                _ => {}
            }
        }
        None
    }
}

fn fixed_tokens(gzip: &[u8]) -> Option<Vec<Token>> {
    let mut bits = Bits { bytes: gzip.get(10..gzip.len().checked_sub(8)?)?, bit: 0 };
    if bits.read(3)? != 3 {
        return None;
    }
    let mut tokens = Vec::new();
    loop {
        let symbol = bits.fixed_symbol()?;
        let length = match symbol {
            0..=255 => {
                tokens.push(Token::Literal(symbol as u8));
                continue;
            }
            256 => return Some(tokens),
            257..=264 => symbol - 254,
            265..=284 => {
                let offset = symbol - 257;
                let extra = u32::from(offset / 4 - 1);
                3 + ((4 + offset % 4) << extra) + bits.read(extra)?
            }
            285 => 258,
            _ => return None,
        };
        let code = bits.read(5)?.reverse_bits() >> 11;
        let distance = if code < 4 {
            code + 1
        } else {
            let extra = u32::from(code / 2 - 1);
            1 + ((2 + code % 2) << extra) + bits.read(extra)?
        };
        tokens.push(Token::Match { length, distance });
    }
}

fn run_block(matcher: &mut Matcher, input: &[u8], end: usize, quantum: u64) -> TestResult {
    matcher.start_block(end).map_err(|e| format!("start at {end}: {e:?}"))?;
    // A finite retry limit also detects a state that cannot resume on a single unit.
    for _ in 0..1_000_000 {
        let mut fuel = quantum;
        if matcher.poll(input, &mut fuel).map_err(|e| format!("poll: {e:?}"))? {
            return Ok(());
        }
        if fuel != 0 || matcher.block().is_some() {
            return Err("yield exposed a partial block or failed to consume its fuel".into());
        }
    }
    Err("matcher failed to complete within the test fuel limit".into())
}

#[test]
fn recorded_greedy_and_lazy_tokens() -> TestResult {
    let (_, after_key) = CASE.split_once("\"/in\":\"").ok_or("missing fixture input")?;
    let (input, _) = after_key.split_once('"').ok_or("unterminated fixture input")?;
    let packed: Vec<_> = SNAP.split("\"stdout\": \"").skip(1)
        .map(|body| body.split_once("\\n\"").map(|(text, _)| text))
        .collect::<Option<_>>().ok_or("missing stdout terminator")?;
    if packed.len() != 3 {
        return Err("expected one gzip stream per recorded level".into());
    }
    let budget = Budget::root(LimitId::CEILING, 2 << 20).map_err(|e| format!("{e:?}"))?;
    for (level, packed) in [1, 6, 9].into_iter().zip(packed) {
        let limits = base64::Base64Limits {
            max_string_length: 128, max_output_size: 128, max_array_elements: 128,
        };
        let wire = base64::decode(packed.as_bytes(), base64::Base64DecodeMode::Strict,
            limits, &budget, &mut |_| Ok(())).map_err(|e| format!("{e:?}"))?;
        let expected = fixed_tokens(wire.as_slice()).ok_or("invalid fixed gzip fixture")?;
        let mut matcher = Matcher::new(level, &budget).map_err(|e| format!("{e:?}"))?;
        run_block(&mut matcher, input.as_bytes(), input.len(), 1)?;
        let (actual, histogram) = matcher.block().ok_or("missing completed block")?;
        if actual.len() != expected.len() {
            return Err(format!("level {level} emitted {} tokens, expected {}", actual.len(), expected.len()).into());
        }
        if let Some(index) = actual.iter().zip(&expected).position(|(a, b)| a != b) {
            return Err(format!("level {level} first differs at token {index}").into());
        }
        let lit_total = histogram.literal_length.iter().sum::<u32>();
        let dist_total = histogram.distance.iter().sum::<u32>();
        if lit_total != actual.len() as u32 + 1 || histogram.literal_length[256] != 1
            || dist_total as usize != expected.iter().filter(|t| matches!(t, Token::Match { .. })).count()
        {
            return Err(format!("level {level} histogram disagrees with tokens").into());
        }
    }
    Ok(())
}
