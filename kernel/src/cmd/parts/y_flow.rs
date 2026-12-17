//! One YAML scalar or flow collection. Block indentation belongs to the caller.
use super::y_format::Doc;
use crate::cmd::jq_core::{json, ArrayId, ObjectId, QueryFail, TextId, Value};
use crate::cmd::support;
use crate::fiber::BYTE_CHUNK;
use crate::mem::{Budget, KBytes, KVec, MemError};
use crate::num::{next_utf8_recovery, parse_f64_strict};

type Read<T> = Result<T, QueryFail>;

fn implicit(raw: &[u8]) -> Option<Value> {
    Some(match raw {
        b"" | b"~" | b"null" | b"Null" | b"NULL" => Value::Null,
        b"true" | b"True" | b"TRUE" => Value::Bool(true),
        b"false" | b"False" | b"FALSE" => Value::Bool(false),
        b".inf" | b".Inf" | b".INF" | b"+.inf" | b"+.Inf" | b"+.INF" => Value::Num(f64::INFINITY),
        b"-.inf" | b"-.Inf" | b"-.INF" => Value::Num(f64::NEG_INFINITY),
        b".nan" | b".NaN" | b".NAN" => Value::Num(f64::NAN),
        [b'0', b'X' | b'O' | b'b' | b'B', ..] => return None,
        [b'+' | b'-', b'I', ..] => return None,
        [b'0'..=b'9' | b'.' | b'-' | b'+', ..] => Value::Num(parse_f64_strict(raw)?),
        _ => return None,
    })
}

fn text(bytes: &[u8], units: u64, doc: &mut Doc<'_>) -> Read<Value> {
    doc.meter.string(units)?;
    doc.meter.charge(bytes.len() as u64 * 2)?;
    let len = u32::try_from(units).map_err(|_| MemError::Overflow)?;
    Ok(Value::Text(doc.values.try_text(bytes, len)?))
}

fn hex(src: &[u8], n: usize) -> Option<u32> {
    src.get(..n)?.iter().try_fold(0u32, |v, &b| Some((v << 4) | char::from(b).to_digit(16)?))
}

// Input begins immediately after the backslash. Return code point and consumed bytes.
fn escape(src: &[u8]) -> Option<(u32, usize)> {
    let cp = match *src.first()? {
        b'0' => 0, b'a' => 7, b'b' => 8, b't' | b'\t' => 9,
        b'n' => 10, b'v' => 11, b'f' => 12, b'r' => 13, b'e' => 27,
        b'N' => 0x85, b'_' => 0xa0, b'L' => 0x2028, b'P' => 0x2029,
        b @ (b' ' | b'"' | b'/' | b'\\') => u32::from(b),
        b @ (b'x' | b'u' | b'U') => {
            let n = match b { b'x' => 2, b'u' => 4, _ => 8 };
            let cp = hex(src.get(1..)?, n)?;
            if (0xd800..0xdc00).contains(&cp) {
                let low = hex(src.get(5..)?.strip_prefix(b"\\u")?, 4)?;
                if !(0xdc00..0xe000).contains(&low) { return None; }
                return Some((0x10000 + ((cp - 0xd800) << 10) + low - 0xdc00, 11));
            }
            return char::from_u32(cp).map(|_| (cp, n + 1));
        }
        _ => return None,
    };
    Some((cp, 1))
}

#[derive(Clone, Copy)]
enum Frame {
    List(ArrayId),
    Map(ObjectId, Option<TextId>),
}

#[derive(Clone, Copy)]
enum Phase {
    Start,
    Tag,
    Plain,
    Quote(u8),
    Colon,
    Comma,
    Comment,
}

/// No borrowed input or document state survives a yield.
pub(crate) struct Flow {
    stack: KVec<Frame>,
    depth: u64,
    phase: Phase,
    at: usize,
    start: usize,
    end: usize,
    units: u64,
    force_text: bool,
    decoded: KBytes,
}

impl Flow {
    /// Start at a byte cursor, accounting for surrounding block containers.
    pub(crate) fn new(at: usize, depth: u64, budget: &Budget) -> Self {
        Self {
            stack: KVec::new_in(budget), depth, phase: Phase::Start, at,
            start: at, end: at, units: 0, force_text: false, decoded: KBytes::new_in(budget),
        }
    }

    fn key(&self) -> bool {
        matches!(self.stack.last(), Some(Frame::Map(_, None)))
    }
}
