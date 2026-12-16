//! Native proof of S1a: the value model, the scalar decoder, the single-root mode and the typed
//! limits of §7.
use super::value::{Value, Values};
use super::{Caps, JsonMode, Meter, Next, QueryFail, Reader};
use crate::fiber::Fail;
use crate::limits::Resolved;
use crate::mem::{Budget, LimitId};
use std::vec::Vec;

/// The failure of one test, printed by the harness; no panic site is added (R4).
#[derive(Debug)]
struct Bad(String);
type T = Result<(), Bad>;

fn bad(what: impl Into<String>) -> Bad {
    Bad(what.into())
}

fn ok(cond: bool, what: &str) -> T {
    if cond {
        Ok(())
    } else {
        Err(bad(what))
    }
}

fn budget() -> Result<Budget, Bad> {
    crate::mem::testing::reset(1 << 30);
    Budget::root(LimitId(40), 1 << 40).map_err(|_| bad("root budget"))
}

/// The default limits, with the named `(name, value)` overrides of §7.
fn caps(set: &[(&str, u64)]) -> Caps {
    let mut limits = Resolved::of_profile(0);
    for (name, value) in set {
        limits.set(name, *value);
    }
    Caps::of_limits(&limits)
}

/// Decodes every root of `src`.
fn run(src: &[u8], mode: JsonMode, caps: Caps) -> Result<(Values, Vec<Value>), QueryFail> {
    let budget = budget().map_err(|_| QueryFail::Fail(Fail::Mem(crate::mem::MemError::Ceiling)))?;
    let mut values = Values::new_in(&budget);
    let mut meter = Meter::new(caps, &budget);
    let mut reader = Reader::new(src, mode, &budget)?;
    let mut roots = Vec::new();
    loop {
        match reader.next(&mut values, &mut meter)? {
            Next::Item(value) => roots.push(value),
            Next::End => return Ok((values, roots)),
        }
    }
}

fn decode(src: &[u8]) -> Result<(Values, Vec<Value>), Bad> {
    run(src, JsonMode::Stream, caps(&[])).map_err(|_| bad("decode"))
}

/// The `jq: parse error:` detail of `src`, without the command-layer prefix and newline.
fn parse_error(src: &[u8]) -> Result<Vec<u8>, Bad> {
    match run(src, JsonMode::Stream, caps(&[])) {
        Err(QueryFail::Parse(text)) => Ok(text.as_slice().to_vec()),
        _ => Err(bad("no parse error")),
    }
}

#[test]
fn values_and_order() -> T {
    let (_values, roots) = decode(b"12true")?;
    ok(roots == [Value::Num(12.0), Value::Bool(true)], "adjacent roots")?;
    let (_values, roots) = decode(b"null true 1.5 -2e3 \"x\"\n")?;
    let kinds = [Value::Null, Value::Bool(true), Value::Num(1.5), Value::Num(-2000.0)];
    ok(roots.len() == 5 && roots[..4] == kinds, "multiline scalar roots")?;
    ok(matches!(roots[4], Value::Text(_)), "text root")
}

#[test]
fn text_payloads() -> T {
    let (values, roots) = decode("\"😀\"".as_bytes())?;
    let Value::Text(text) = roots[0] else { return Err(bad("text")) };
    ok(values.units(text) == 2 && values.text(text).len() == 4, "astral pair is two units")?;
    let (values, roots) = decode(b"\"\\ud83d\"")?;
    let Value::Text(text) = roots[0] else { return Err(bad("text")) };
    ok(values.text(text) == [0xED, 0xA0, 0xBD] && values.units(text) == 1, "isolated surrogate is reversible")?;
    // Invalid UTF-8 makes the whole source Latin-1 (§5.2).
    let (values, roots) = decode(&[b'"', 0xE9, b'"'])?;
    let Value::Text(text) = roots[0] else { return Err(bad("text")) };
    ok(values.text(text) == [0xC3, 0xA9], "latin-1 source")?;
    let (_values, roots) = decode(b"\"a\" \"a\"")?;
    ok(roots[0] == roots[1], "equal texts share one payload")
}

#[test]
fn stream_diagnostics() -> T {
    let cases: [(&[u8], &[u8]); 9] = [
        (b"01", b"Unexpected number in JSON at position 1 (line 1 column 2)"),
        (b"1.", b"Unterminated fractional number in JSON at position 2 (line 1 column 3)"),
        (b"1e", b"Exponent part is missing a number in JSON at position 2 (line 1 column 3)"),
        (b"1-2", b"Unexpected non-whitespace character after JSON at position 1 (line 1 column 2)"),
        (b"+1", b"Invalid JSON at position 0: unexpected '+1'"),
        (b"1,2", b"Invalid JSON at position 1: unexpected ',2'"),
        (b"1\nz abc", b"Invalid JSON at position 2: unexpected 'z'"),
        // The ten-unit boundary counts UTF-16 units and may cut an astral scalar in two (just-bash
        // keeps the lone high surrogate; a whole pair at unit eight stays whole).
        (b"zzzzzzzzz\xF0\x9F\x98\x80zz", b"Invalid JSON at position 0: unexpected 'zzzzzzzzz\xED\xA0\xBD'"),
        (b"zzzzzzzz\xF0\x9F\x98\x80zz", b"Invalid JSON at position 0: unexpected 'zzzzzzzz\xF0\x9F\x98\x80'"),
    ];
    for (src, want) in cases {
        ok(parse_error(src)?.as_slice() == want, "recorded diagnostic")?;
    }
    Ok(())
}

fn limit_name(src: &[u8], mode: JsonMode, name: &str, cap: u64) -> Result<String, Bad> {
    match run(src, mode, caps(&[(name, cap)])) {
        Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) => Ok(limit.to_string()),
        Err(QueryFail::Fail(Fail::RawLimit { limit, .. })) => Ok(limit.to_string()),
        _ => Err(bad(format!("{name}: no typed limit"))),
    }
}

#[test]
fn typed_limits_and_modes() -> T {
    ok(limit_name(b"\"abc\"", JsonMode::Stream, "maxStringLength", 2)? == "maxStringLength", "string")?;
    ok(limit_name(b"1 2 3", JsonMode::Stream, "maxWorkUnits", 0)? == "maxWorkUnits", "work")?;
    let caps = caps(&[]);
    ok(run(b"  1  ", JsonMode::Single, caps).is_ok(), "outer whitespace")?;
    match run(b"1 2", JsonMode::Single, caps) {
        Err(QueryFail::Parse(text)) => ok(text.as_slice() == b"Unexpected non-whitespace character after JSON at position 2", "trailing root"),
        _ => Err(bad("two roots accepted")),
    }
}
