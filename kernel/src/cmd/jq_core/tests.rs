//! Native proof of S1: the three recorded oracle cases replayed through the decoder, the value
//! model, the single-root mode and the typed limits of §7.
use super::value::{Value, Values};
use super::{Caps, JsonMode, Meter, Next, QueryFail, Reader};
use crate::fiber::Fail;
use crate::limits::Resolved;
use crate::mem::{Budget, KVec, LimitId};
use std::{fs, vec::Vec};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../test/cases/l15a1-s1");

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

fn keys_of(values: &Values, value: Value) -> Result<Vec<Vec<u8>>, Bad> {
    let Value::Object(id) = value else { return Err(bad("not an object")) };
    let mut keys = KVec::new_in(values.budget());
    let mut meter = Meter::new(caps(&[]), values.budget());
    values.keys_in_order(id, &mut keys, &mut meter).map_err(|_| bad("keys"))?;
    Ok(keys.as_slice().iter().map(|k| values.text(*k).to_vec()).collect())
}

/// The first element of an array value, or the text of a text value.
fn first(values: &Values, value: Value) -> Result<Value, Bad> {
    match value {
        Value::Array(id) => values.array(id).first().copied().ok_or_else(|| bad("empty array")),
        _ => Err(bad("not an array")),
    }
}

/// A recorded case or snapshot document, decoded by the decoder under test.
struct Doc {
    values: Values,
    root: Value,
}

impl Doc {
    fn load(path: &str) -> Result<Doc, Bad> {
        let raw = fs::read(path).map_err(|_| bad(format!("read {path}")))?;
        let budget = budget()?;
        let mut values = Values::new_in(&budget);
        let mut meter = Meter::new(caps(&[]), &budget);
        let mut reader = Reader::new(&raw, JsonMode::Single, &budget).map_err(|_| bad(format!("decode {path}")))?;
        match reader.next(&mut values, &mut meter) {
            Ok(Next::Item(root)) => Ok(Doc { values, root }),
            _ => Err(bad(format!("decode {path}"))),
        }
    }

    fn field(&mut self, value: Value, name: &str) -> Option<Value> {
        let Value::Object(id) = value else { return None };
        let key = self.values.try_text(name.as_bytes(), name.len() as u32).ok()?;
        self.values.object_get(id, key)
    }

    fn text(&self, value: Value) -> Option<Vec<u8>> {
        match value {
            Value::Text(id) => Some(self.values.text(id).to_vec()),
            _ => None,
        }
    }

    fn list(&mut self, name: &str) -> Result<Vec<Value>, Bad> {
        let Some(Value::Array(id)) = self.field(self.root, name) else { return Err(bad("missing array")) };
        Ok(self.values.array(id).to_vec())
    }
}

#[test]
fn recorded_cases_replay() -> T {
    for case in ["01-primitives-and-roots", "02-stream-errors", "03-strings-and-unicode"] {
        replay(case)?;
    }
    Ok(())
}

fn replay(case: &str) -> T {
    let mut cases = Doc::load(&format!("{DIR}/{case}.case.json"))?;
    let mut snaps = Doc::load(&format!("{DIR}/{case}.snap.json"))?;
    let steps = cases.list("steps")?;
    let recorded = snaps.list("steps")?;
    if steps.len() != recorded.len() || steps.is_empty() {
        return Err(bad(format!("{case}: step count")));
    }
    for (index, (step, snap)) in steps.iter().zip(recorded.iter()).enumerate() {
        let stdin = cases.field(*step, "stdin").and_then(|v| cases.text(v)).unwrap_or_default();
        let stderr = snaps.field(*snap, "stderr").and_then(|v| snaps.text(v)).unwrap_or_default();
        let stdout = snaps.field(*snap, "stdout").and_then(|v| snaps.text(v)).unwrap_or_default();
        let got = match run(&stdin, JsonMode::Stream, caps(&[])) {
            Ok((_, roots)) => Ok(roots.len()),
            Err(QueryFail::Parse(text)) => Err(text.as_slice().to_vec()),
            Err(_) => return Err(bad(format!("{case} step {index}: non-parse failure"))),
        };
        if stderr.is_empty() {
            ok(got == Ok(stdout.iter().filter(|&&b| b == b'\n').count()), &format!("{case} step {index}: roots"))?;
            continue;
        }
        let detail = stderr.strip_prefix(b"jq: parse error: ").and_then(|s| s.strip_suffix(b"\n")).unwrap_or(&[]);
        ok(got == Err(detail.to_vec()), &format!("{case} step {index}: diagnostic"))?;
    }
    Ok(())
}

#[test]
fn values_and_order() -> T {
    let (_values, roots) = decode(b"12true")?;
    ok(roots == [Value::Num(12.0), Value::Bool(true)], "adjacent roots")?;
    let (_values, roots) = decode(b"null true 1.5 -2e3 \"x\"\n[1,{\"a\":2}]\n")?;
    let kinds = [Value::Null, Value::Bool(true), Value::Num(1.5), Value::Num(-2000.0)];
    ok(roots.len() == 6 && roots[..4] == kinds, "multiline primitive roots")?;
    ok(matches!(roots[4], Value::Text(_)) && matches!(roots[5], Value::Array(_)), "text and container roots")?;
    let (values, roots) = decode(b"{\"2\":\"a\",\"1\":\"b\",\"10\":\"c\",\"x\":\"d\"}")?;
    ok(keys_of(&values, roots[0])? == [b"1".to_vec(), b"2".to_vec(), b"10".to_vec(), b"x".to_vec()], "index keys first")?;
    let (mut values, roots) = decode(b"{\"a\":1,\"a\":2,\"b\":3}")?;
    ok(keys_of(&values, roots[0])? == [b"a".to_vec(), b"b".to_vec()], "replacement keeps the position")?;
    let key = values.try_text(b"a", 1).map_err(|_| bad("key"))?;
    let Value::Object(id) = roots[0] else { return Err(bad("object")) };
    ok(values.object_get(id, key) == Some(Value::Num(2.0)), "later duplicate wins")?;
    Ok(())
}

#[test]
fn text_payloads() -> T {
    let (values, roots) = decode("[\"😀\"]".as_bytes())?;
    let inner = first(&values, roots[0])?;
    let Value::Text(text) = inner else { return Err(bad("text")) };
    ok(values.units(text) == 2 && values.text(text).len() == 4, "astral pair is two units")?;
    let (values, roots) = decode(b"[\"\\ud83d\"]")?;
    let Value::Text(text) = first(&values, roots[0])? else { return Err(bad("text")) };
    ok(values.text(text) == [0xED, 0xA0, 0xBD] && values.units(text) == 1, "isolated surrogate is reversible")?;
    // Invalid UTF-8 makes the whole source Latin-1 (§5.2).
    let (values, roots) = decode(&[b'[', b'"', 0xE9, b'"', b']'])?;
    let Value::Text(text) = first(&values, roots[0])? else { return Err(bad("text")) };
    ok(values.text(text) == [0xC3, 0xA9], "latin-1 source")?;
    let (values, roots) = decode(b"[\"a\",\"a\"]")?;
    let Value::Array(id) = roots[0] else { return Err(bad("array")) };
    ok(values.array(id)[0] == values.array(id)[1], "equal texts share one payload")?;
    Ok(())
}

/// The `jq: parse error:` detail of `src`, without the command-layer prefix and newline.
fn parse_error(src: &[u8]) -> Result<Vec<u8>, Bad> {
    match run(src, JsonMode::Stream, caps(&[])) {
        Err(QueryFail::Parse(text)) => Ok(text.as_slice().to_vec()),
        _ => Err(bad("no parse error")),
    }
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

#[test]
fn index_order_is_sorted_and_metered() -> T {
    let mut src = Vec::from(*b"{");
    for n in (0..4_096).rev() {
        src.extend_from_slice(format!("\"{n}\":0,").as_bytes());
    }
    src.extend_from_slice(b"\"x\":0}");
    let (values, roots) = decode(&src)?;
    let keys = keys_of(&values, roots[0])?;
    ok(keys.len() == 4_097 && keys[0] == b"0" && keys[4_095] == b"4095" && keys[4_096] == b"x", "reverse keys")?;
    let Value::Object(id) = roots[0] else { return Err(bad("object")) };
    let mut keys = KVec::new_in(values.budget());
    let mut meter = Meter::new(caps(&[("maxWorkUnits", 1_000)]), values.budget());
    match values.keys_in_order(id, &mut keys, &mut meter) {
        Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) => ok(limit.to_string() == "maxWorkUnits", "sort work"),
        _ => Err(bad("the sort is not metered")),
    }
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
    ok(limit_name(b"[[[1]]]", JsonMode::Stream, "maxQueryDepth", 2)? == "maxQueryDepth", "depth")?;
    ok(limit_name(b"[1,2,3]", JsonMode::Stream, "maxQueryElements", 2)? == "maxQueryElements", "elements")?;
    ok(limit_name(b"[1,2,3]", JsonMode::Stream, "maxArrayElements", 2)? == "maxArrayElements", "array")?;
    ok(limit_name(b"\"abc\"", JsonMode::Stream, "maxStringLength", 2)? == "maxStringLength", "string")?;
    ok(limit_name(b"[1,2,3]", JsonMode::Stream, "maxWorkUnits", 0)? == "maxWorkUnits", "work")?;
    // The scan of an unclosed root is charged as well, so depth refuses it too (§7).
    ok(limit_name(b"[[[", JsonMode::Stream, "maxQueryDepth", 2)? == "maxQueryDepth", "unclosed")?;
    let caps = caps(&[]);
    ok(run(b"  1  ", JsonMode::Single, caps).is_ok(), "outer whitespace")?;
    match run(b"1 2", JsonMode::Single, caps) {
        Err(QueryFail::Parse(text)) => ok(text.as_slice() == b"Unexpected non-whitespace character after JSON at position 2", "trailing root"),
        _ => Err(bad("two roots accepted")),
    }
}

#[test]
fn nesting_is_iterative() -> T {
    let mut src = Vec::new();
    for _ in 0..20_000 {
        src.push(b'[');
    }
    src.push(b'1');
    for _ in 0..20_000 {
        src.push(b']');
    }
    let (values, roots) = run(&src, JsonMode::Stream, caps(&[("maxQueryDepth", 50_000)])).map_err(|_| bad("deep"))?;
    let (mut depth, mut value) = (0, roots[0]);
    while let Value::Array(id) = value {
        depth += 1;
        value = values.array(id)[0];
    }
    ok(depth == 20_000 && value == Value::Num(1.0), "deep value decodes and walks")
}
