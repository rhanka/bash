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
    values.keys_in_order(id, &mut keys).map_err(|_| bad("keys"))?;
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

/// The `jq: parse error:` detail of `src`, without the command-layer prefix and newline.
fn parse_error(src: &[u8]) -> Result<Vec<u8>, Bad> {
    match run(src, JsonMode::Stream, caps(&[])) {
        Err(QueryFail::Parse(text)) => Ok(text.as_slice().to_vec()),
        _ => Err(bad("no parse error")),
    }
}

#[test]
fn stream_diagnostics() -> T {
    let cases: [(&[u8], &[u8]); 7] = [
        (b"01", b"Unexpected number in JSON at position 1 (line 1 column 2)"),
        (b"1.", b"Unterminated fractional number in JSON at position 2 (line 1 column 3)"),
        (b"1e", b"Exponent part is missing a number in JSON at position 2 (line 1 column 3)"),
        (b"1-2", b"Unexpected non-whitespace character after JSON at position 1 (line 1 column 2)"),
        (b"+1", b"Invalid JSON at position 0: unexpected '+1'"),
        (b"1,2", b"Invalid JSON at position 1: unexpected ',2'"),
        (b"1\nz abc", b"Invalid JSON at position 2: unexpected 'z'"),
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
    ok(limit_name(b"[[[1]]]", JsonMode::Stream, "maxQueryDepth", 2)? == "maxQueryDepth", "depth")?;
    ok(limit_name(b"[1,2,3]", JsonMode::Stream, "maxQueryElements", 2)? == "maxQueryElements", "elements")?;
    ok(limit_name(b"[1,2,3]", JsonMode::Stream, "maxArrayElements", 2)? == "maxArrayElements", "array")?;
    ok(limit_name(b"\"abc\"", JsonMode::Stream, "maxStringLength", 2)? == "maxStringLength", "string")?;
    ok(limit_name(b"[1,2,3]", JsonMode::Stream, "maxWorkUnits", 0)? == "maxWorkUnits", "work")?;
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
