//! `getopts optstring name [args ...]` (§5.3): a pure function of the
//! `OPTIND` / `__GETOPTS_CHARINDEX` env vars plus the scanned words. One
//! call consumes at most one option character. Number parsing follows the
//! reference's prefix parse (unset or empty `OPTIND` starts at 1; a value
//! with no digit prefix ends the scan without writing state).
use crate::limits::I_STRING_LENGTH;
use super::expand::number;
use super::syntax::{identifier, utf16_len};
use super::xform::{char_count, char_slice};
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Ci {
    Start,
    At(i64),
    Bad,
}

/// JS `parseInt(s, 10)` prefix: leading whitespace, sign, digit prefix.
fn parse_int_prefix(s: &[u8]) -> Option<i64> {
    let mut i = 0usize;
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let neg = s.get(i) == Some(&b'-');
    if matches!(s.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let start = i;
    let mut v = 0.0f64;
    while i < s.len() && s[i].is_ascii_digit() {
        v = v * 10.0 + f64::from(s[i] - b'0');
        i += 1;
    }
    (i > start).then_some((if neg { -v } else { v }) as i64)
}

fn scalar_at(s: &[u8], idx: usize, count: usize) -> Option<&[u8]> {
    (idx < count).then(|| char_slice(s, idx, idx + 1))
}

/// `Some(has_arg)` when `ch` is an option scalar in the optstring remainder.
fn find_opt(def: &[u8], ch: &[u8]) -> Option<bool> {
    let count = char_count(def);
    (0..count).find_map(|i| {
        (scalar_at(def, i, count) == Some(ch))
            .then(|| scalar_at(def, i + 1, count) == Some(b":".as_slice()))
    })
}

struct Outcome {
    name: KBytes,
    optarg: KBytes,
    optind: Option<i64>,
    ci: Option<i64>,
    code: i32,
    diag: Option<(bool, KBytes)>,
}
