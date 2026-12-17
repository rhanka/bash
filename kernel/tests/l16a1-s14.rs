use sentropic_bash_kernel::{base64, mem};
use mem::{Budget, LimitId};

#[path = "../src/cmd/parts/lz77.rs"]
mod lz77;
use lz77::{Matcher, Token};

const CASE: &str = include_str!("../../test/cases/l16a1-s14/33-lazy.case.json");
const SNAP: &str = include_str!("../../test/cases/l16a1-s14/33-lazy.snap.json");
type TestResult = Result<(), Box<dyn std::error::Error>>;

mod common;

fn test_budget(id: LimitId) -> Result<Budget, String> {
    // Parallel matchers share the native allocator's 1 MiB bootstrap ceiling.
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| { common::start(); });
    Budget::root(id, 2 << 20).map_err(|e| format!("{e:?}"))
}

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
    // A level-9 chain can compare 4096 candidates of up to 258 bytes.
    for _ in 0..2_000_000 {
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
    let budget = test_budget(LimitId::CEILING)?;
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

#[test]
fn block_history_respects_encoder_distance_limit() -> TestResult {
    let budget = test_budget(LimitId::CEILING)?;
    for (distance, collision, matched) in [
        (32_506, false, true), (32_507, false, false), (32_768, false, false),
        (32_505, true, true), (32_506, true, false),
    ] {
        let at = 1 + distance;
        let key = [0xfe, 0xff, 0x81, 0x55];
        let mut input = vec![0; at + key.len() + 1];
        input[0] = b'_';
        if collision {
            // Different triple with the same hash puts the key behind the head.
            input[500..504].copy_from_slice(&[0xfe, 0xfe, 0xa1, 0x55]);
        }
        input[1..5].copy_from_slice(&key);
        input[at..at + 4].copy_from_slice(&key);
        input[at + 4] = b'!';
        let mut matcher = Matcher::new(6, &budget).map_err(|e| format!("{e:?}"))?;
        run_block(&mut matcher, &input, at, 4096)?;
        run_block(&mut matcher, &input, at + 4, 1)?;
        let (tokens, histogram) = matcher.block().ok_or("missing cross-block tokens")?;
        if matched {
            if tokens != [Token::Match { length: 4, distance: distance as u16 }]
                || histogram.literal_length[258] != 1
                || histogram.distance[29] != 1
            {
                return Err("window-edge match escaped its block or used the wrong code".into());
            }
        } else if tokens != key.map(Token::Literal)
            || histogram.distance.iter().any(|&count| count != 0)
        {
            return Err("match used expired history".into());
        }
        run_block(&mut matcher, &input, at + 4, 1)?;
        let (tokens, histogram) = matcher.block().ok_or("missing empty block")?;
        if !tokens.is_empty() || histogram.literal_length.iter().sum::<u32>() != 1 {
            return Err("empty block should contain only the end symbol".into());
        }
    }
    Ok(())
}

fn check_tail(level: u8, input: &[u8], tail: &[Token]) -> TestResult {
    let budget = test_budget(LimitId::CEILING)?;
    let mut matcher = Matcher::new(level, &budget).map_err(|e| format!("{e:?}"))?;
    run_block(&mut matcher, input, input.len(), 1)?;
    let (tokens, _) = matcher.block().ok_or("missing tokens")?;
    if !tokens.ends_with(tail) {
        return Err(format!("unexpected token suffix at level {level}, input length {}", input.len()).into());
    }
    Ok(())
}

#[test]
fn lazy_lookahead_stops_at_the_level_cutoff() -> TestResult {
    use Token::{Literal, Match};
    for (level, cutoff) in [(4, 4), (5, 16), (6, 16), (7, 32), (8, 128), (9, 258)] {
        for size in [cutoff - 1, cutoff] {
            let pattern: Vec<u8> = (0..(size + 8).min(258)).map(|i| 65 + (i % 180) as u8).collect();
            let input = [b"_Q".as_slice(), &pattern[..size - 1], b"#%", &pattern, b"&Q", &pattern, b"!"].concat();
            let len = pattern.len() as u16;
            let distance = len + 2;
            // At level 6 the cutoff keeps Q and the next 15 bytes together.
            let tail = if size < cutoff {
                [Literal(b'Q'), Match { length: len, distance }, Literal(b'!')]
            } else {
                let length = size as u16;
                let first = Match { length, distance: length + len + 3 };
                let last = if length == 258 { Literal(pattern[257]) } else { Match { length: 9, distance } };
                [first, last, Literal(b'!')]
            };
            check_tail(level, &input, &tail)?;
        }
    }
    Ok(())
}

#[test]
fn distant_triples_are_only_useful_at_fast_levels() -> TestResult {
    for distance in [4096, 4097, 5000] {
        let mut input = b"_xyzA".to_vec();
        input.resize(1 + usize::from(distance), 0);
        input.extend_from_slice(b"xyzB");
        for level in 1..=9 {
            if level <= 3 || distance == 4096 {
                check_tail(level, &input, &[Token::Match { length: 3, distance }, Token::Literal(b'B')])?;
            } else {
                check_tail(level, &input, &b"xyzB".map(Token::Literal))?;
            }
        }
    }
    Ok(())
}

#[test]
fn good_pending_match_quarters_the_lookahead_chain() -> TestResult {
    use Token::{Literal, Match};
    let pattern = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmn";
    // At level 4 the good length already stops lookahead. At higher levels
    // the recent Q prefix and n copies of ABC! precede the full ABC match.
    for (level, good, probes) in [(5, 8, 8), (6, 8, 32), (7, 8, 64), (8, 32, 256), (9, 32, 1024)] {
        for (size, n, reached) in [(good, probes - 2, true), (good, probes - 1, false), (good - 1, probes - 1, true)] {
            let input = [
                b"_%".as_slice(), pattern, b"#", &b"ABC!".repeat(n), b"Q",
                &pattern[..size - 1], b"?&Q", pattern, b"$",
            ].concat();
            let distance = (input.len() - pattern.len() - 3) as u16;
            let length = size as u16;
            let tail = if reached {
                [Literal(b'Q'), Match { length: 40, distance }, Literal(b'$')]
            } else {
                [Match { length, distance: length + 2 }, Match { length: 41 - length, distance }, Literal(b'$')]
            };
            check_tail(level, &input, &tail)?;
        }
    }
    Ok(())
}

#[test]
fn position_zero_is_the_empty_chain_marker() -> TestResult {
    let budget = test_budget(LimitId::CEILING)?;
    for level in [1, 6, 9] {
        let input = b"xyzAxyzBxyzC";
        let mut matcher = Matcher::new(level, &budget).map_err(|e| format!("{e:?}"))?;
        run_block(&mut matcher, input, input.len(), 1)?;
        let (tokens, _) = matcher.block().ok_or("missing tokens")?;
        if tokens.get(..8) != Some(b"xyzAxyzB".map(Token::Literal).as_slice())
            || tokens.get(8..) != Some(&[Token::Match { length: 3, distance: 4 }, Token::Literal(b'C')])
        {
            return Err(format!("level {level} indexed position zero or lost the next triple").into());
        }
    }
    Ok(())
}

#[test]
fn charged_limits_and_cancellation() -> TestResult {
    let id = LimitId(123);
    let budget = test_budget(id)?;
    let mut matcher = Matcher::new(1, &budget).map_err(|e| format!("{e:?}"))?;
    let window_bytes = budget.used();
    budget.set_cap(window_bytes - 1);
    let limit = lz77::Error::Memory(mem::MemError::Limit(id));
    if Matcher::new(1, &budget).err() != Some(limit) || budget.used() != window_bytes {
        return Err("failed construction retained its allocation".into());
    }

    let exact = window_bytes + size_of::<Token>() as u64;
    budget.set_cap(exact - 1);
    if matcher.start_block(1) != Err(limit) || matcher.block().is_none() {
        return Err("failed reservation changed the current block".into());
    }
    budget.set_cap(exact);
    matcher.start_block(1).map_err(|e| format!("{e:?}"))?;
    if budget.used() != exact || matcher.start_block(1) != Err(lz77::Error::InvalidBlock) {
        return Err("active block did not retain its exact reservation".into());
    }

    let mut fuel = 0;
    if matcher.poll(b"\0", &mut fuel) != Ok(false) || matcher.block().is_some() {
        return Err("zero fuel should expose no progress".into());
    }
    let mut fuel = 1;
    if matcher.poll(b"\0", &mut fuel) != Ok(false) || fuel != 0 {
        return Err("partial initialization did not yield".into());
    }
    drop(matcher);
    if budget.used() != 0 {
        return Err("cancellation retained charged storage".into());
    }
    Ok(())
}
