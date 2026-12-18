//! Native proof of S1 and S2: the recorded oracle cases replayed through the decoder and the writer,
//! the value model, the single-root mode, the renderer styles and the typed limits of §7.
use super::value::{text_cmp, Value, Values};
use super::{parse, Caps, Eval, JsonMode, Meter, Next, QueryFail, Reader, Style, Writer};
use crate::fiber::Fail;
use crate::limits::Resolved;
use crate::mem::{Budget, KChunks, KVec, LimitId};
use std::{fs, vec::Vec};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../test/cases/l15a1-s1");
const S2: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../test/cases/l15a1-s2");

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

/// The style of one recorded `jq` step of this slice: `.` and the flags of §5.1 in use, as bundles or
/// long forms.
fn style_of(script: &str) -> Result<Style, Bad> {
    let mut style = Style::default();
    let mut filter = false;
    for word in script.split(' ').filter(|w| !w.is_empty()) {
        if word == "jq" {
            continue;
        }
        if word == "." {
            filter = true;
            continue;
        }
        if word == "--tab" {
            style.tab = true;
            continue;
        }
        let Some(bundle) = word.strip_prefix('-').filter(|b| !b.is_empty() && !b.starts_with('-')) else {
            return Err(bad(format!("unsupported step word {word}")));
        };
        for flag in bundle.chars() {
            match flag {
                'c' => style.compact = true,
                'r' => style.raw = true,
                'j' => style.join = true,
                'S' => style.sort = true,
                _ => return Err(bad(format!("unsupported flag {flag}"))),
            }
        }
    }
    if !filter {
        return Err(bad(format!("no filter in {script}")));
    }
    Ok(style)
}

/// Reads and clears the staged bytes of `out`.
fn drain(out: &mut KChunks, into: &mut Vec<u8>) {
    let mut buf = vec![0u8; out.len() as usize];
    let got = out.read_at(0, &mut buf);
    into.extend_from_slice(buf.get(..got).unwrap_or_default());
    out.clear();
}

/// Every root rendered with `style`, collecting the pieces a caller would flush. Returns the bytes and
/// the largest piece staged between two yields.
fn render(values: &Values, roots: &[Value], style: Style, caps: Caps) -> Result<(Vec<u8>, u64), QueryFail> {
    let budget = values.budget();
    let mut out = KChunks::new_in(budget);
    let mut meter = Meter::new(caps, budget);
    let mut writer = Writer::new(style, budget);
    let (mut bytes, mut staged) = (Vec::new(), 0u64);
    for root in roots {
        loop {
            match writer.poll(*root, values, &mut meter, &mut out)? {
                Next::Item(()) => {
                    staged = staged.max(out.len());
                    drain(&mut out, &mut bytes);
                }
                Next::End => {
                    staged = staged.max(out.len());
                    drain(&mut out, &mut bytes);
                    break;
                }
            }
        }
    }
    Ok((bytes, staged))
}

/// The rendered bytes of a decoded source with `style`.
fn rendered(src: &[u8], style: Style) -> Result<Vec<u8>, Bad> {
    let (values, roots) = decode(src)?;
    render(&values, &roots, style, caps(&[])).map(|(bytes, _)| bytes).map_err(|_| bad("render"))
}

fn compact() -> Style {
    Style { compact: true, ..Style::default() }
}

#[test]
fn recorded_render_cases_replay() -> T {
    for case in ["04-render-json-and-numbers", "05-render-options-and-order", "05b-control-escapes-and-inline-containers"] {
        replay_render(case)?;
    }
    Ok(())
}

/// Replays one S2 case: every step's stdin is rendered with the flags of its script and compared to the
/// recorded stdout byte for byte.
fn replay_render(case: &str) -> T {
    let mut cases = Doc::load(&format!("{S2}/{case}.case.json"))?;
    let mut snaps = Doc::load(&format!("{S2}/{case}.snap.json"))?;
    let steps = cases.list("steps")?;
    let recorded = snaps.list("steps")?;
    if steps.len() != recorded.len() || steps.is_empty() {
        return Err(bad(format!("{case}: step count")));
    }
    for (index, (step, snap)) in steps.iter().zip(recorded.iter()).enumerate() {
        let script = cases.field(*step, "script").and_then(|v| cases.text(v)).unwrap_or_default();
        let stdin = cases.field(*step, "stdin").and_then(|v| cases.text(v)).unwrap_or_default();
        let want = snaps.field(*snap, "stdout").and_then(|v| snaps.text(v)).unwrap_or_default();
        let stderr = snaps.field(*snap, "stderr").and_then(|v| snaps.text(v)).unwrap_or_default();
        let style = style_of(&std::str::from_utf8(&script).unwrap_or_default())?;
        ok(stderr.is_empty(), &format!("{case} step {index}: recorded stderr"))?;
        let (values, roots) = run(&stdin, JsonMode::Stream, caps(&[])).map_err(|_| bad(format!("{case} step {index}: decode")))?;
        let (got, _) = render(&values, &roots, style, caps(&[])).map_err(|_| bad(format!("{case} step {index}: render")))?;
        ok(got == want, &format!("{case} step {index}: {:?} != {:?}", show(&got), show(&want)))?;
    }
    Ok(())
}

/// The first bytes of a mismatch, for a test message.
fn show(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes.get(..160).unwrap_or(bytes)).into_owned()
}

#[test]
fn json_styles() -> T {
    let src = b"{\"b\":[1,2],\"a\":{\"d\":[]},\"z\":\"x\"}";
    ok(rendered(src, Style::default())? == b"{\n  \"b\": [\n    1,\n    2\n  ],\n  \"a\": {\n    \"d\": []\n  },\n  \"z\": \"x\"\n}\n", "pretty")?;
    ok(rendered(src, compact())? == b"{\"b\":[1,2],\"a\":{\"d\":[]},\"z\":\"x\"}\n", "compact")?;
    let tab = Style { tab: true, ..Style::default() };
    ok(rendered(b"{\"a\":[1]}", tab)? == b"{\n\t\"a\": [\n\t\t1\n\t]\n}\n", "tab indent")?;
    ok(rendered(b"{\"a\":[1]}", Style { tab: true, compact: true, ..Style::default() })? == b"{\"a\":[1]}\n", "compact beats tab")?;
    let sorted = Style { sort: true, compact: true, ..Style::default() };
    ok(rendered(b"{\"b\":1,\"A\":2,\"10\":3,\"9\":4}", sorted)? == b"{\"10\":3,\"9\":4,\"A\":2,\"b\":1}\n", "sorted keys")?;
    ok(rendered(b"[[],{},[[]]]", compact())? == b"[[],{},[[]]]\n", "inline empty containers")?;
    ok(rendered(b"null true 1.5 -0 1e21", compact())? == b"null\ntrue\n1.5\n0\n1e+21\n", "scalar spelling")?;
    ok(rendered(b"[1e400,-1e400]", compact())? == b"[null,null]\n", "nonfinite is null")?;
    Ok(())
}

#[test]
fn raw_and_join_framing() -> T {
    let raw = Style { raw: true, ..Style::default() };
    ok(rendered(b"\"a\\nb\\u0000c\"", raw)? == b"a\nb\x00c\n", "raw keeps the bytes")?;
    ok(rendered(b"[1,\"two\"]", raw)? == b"[\n  1,\n  \"two\"\n]\n", "containers stay JSON")?;
    let join = Style { join: true, compact: true, ..Style::default() };
    ok(rendered(b"1 2.5 true", join)? == b"12.5true", "join drops the result LF")?;
    let both = Style { raw: true, join: true, ..Style::default() };
    ok(rendered(b"\"a\" \"b\"", both)? == b"ab", "raw and join")?;
    ok(rendered(b"\"\"", raw)? == b"\n", "an empty raw string is its LF")?;
    Ok(())
}

#[test]
fn escapes_and_order() -> T {
    ok(rendered(b"\"\\u0000\\u0001\\b\\f\\n\\r\\t\\u007f\\\"\\\\/\"", compact())? == b"\"\\u0000\\u0001\\b\\f\\n\\r\\t\x7f\\\"\\\\/\"\n", "escape table")?;
    ok(rendered("\"caf\u{e9} \u{1f600}\"".as_bytes(), compact())? == "\"caf\u{e9} \u{1f600}\"\n".as_bytes(), "valid Unicode stays literal")?;
    ok(rendered(b"\"\\ud83d\"", compact())? == b"\"\\ud83d\"\n", "isolated surrogate is an ASCII escape")?;
    ok(rendered(b"\"\\ud83d\"", Style { raw: true, ..Style::default() })? == [0xEF, 0xBF, 0xBD, b'\n'], "raw surrogate is U+FFFD")?;
    ok(text_cmp(b"a", b"ab") == core::cmp::Ordering::Less, "prefix sorts first")?;
    let astral = "\u{1f600}".as_bytes();
    let private = "\u{e000}".as_bytes();
    ok(text_cmp(astral, private) == core::cmp::Ordering::Less, "UTF-16 units order an astral pair before U+E000")?;
    ok(text_cmp(b"10", b"9") == core::cmp::Ordering::Less, "keys compare as text")?;
    let (values, roots) = decode(b"{\"2\":\"a\",\"1\":\"b\",\"x\":\"c\"}")?;
    let Value::Object(id) = roots[0] else { return Err(bad("object")) };
    let mut keys = KVec::new_in(values.budget());
    let mut meter = Meter::new(caps(&[]), values.budget());
    values.keys_view(id, true, &mut keys, &mut meter).map_err(|_| bad("keys"))?;
    let sorted: Vec<Vec<u8>> = keys.as_slice().iter().map(|k| values.text(*k).to_vec()).collect();
    ok(sorted == [b"1".to_vec(), b"2".to_vec(), b"x".to_vec()], "sorted view of index keys")?;
    // The `-S` sort reserves its comparisons, so a crafted object meets `maxWorkUnits` (§7).
    let mut tight = Meter::new(caps(&[("maxWorkUnits", 1)]), values.budget());
    match values.keys_view(id, true, &mut keys, &mut tight) {
        Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) => ok(limit == "maxWorkUnits", "sorted work")?,
        _ => return Err(bad("the -S sort is not metered")),
    }
    Ok(())
}

#[test]
fn rendering_is_iterative_and_bounded() -> T {
    let mut src = Vec::new();
    src.push(b'[');
    for _ in 0..20_000 {
        src.extend_from_slice(b"[");
    }
    src.extend_from_slice(b"1");
    for _ in 0..20_000 {
        src.extend_from_slice(b"]");
    }
    src.push(b']');
    let (values, roots) = run(&src, JsonMode::Stream, caps(&[("maxQueryDepth", 50_000)])).map_err(|_| bad("deep"))?;
    let (bytes, _) = render(&values, &roots, compact(), caps(&[("maxQueryDepth", 50_000)])).map_err(|_| bad("deep render"))?;
    ok(bytes.len() == 40_004 && bytes.first() == Some(&b'[') && bytes.last() == Some(&b'\n'), "deep value renders iteratively")?;
    // A payload longer than one piece yields to the caller and never stages more than one stage plus a piece.
    let mut long = Vec::new();
    long.push(b'"');
    long.extend(std::iter::repeat(b'x').take(40_000));
    long.push(b'"');
    let (values, roots) = decode(&long)?;
    let (bytes, staged) = render(&values, &roots, compact(), caps(&[])).map_err(|_| bad("long render"))?;
    ok(bytes.len() == 40_003 && staged <= 8_192 + 512, "bounded staging")?;
    // An object key is spelled in the same bounded pieces, one poll at a time.
    let mut object = Vec::from(*b"{\"");
    object.extend(std::iter::repeat(b'x').take(40_000));
    object.extend_from_slice(b"\":1}");
    let (values, roots) = decode(&object)?;
    let (bytes, staged) = render(&values, &roots, compact(), caps(&[])).map_err(|_| bad("long key"))?;
    ok(bytes.len() == 40_007 && bytes.first() == Some(&b'{') && bytes.get(2) == Some(&b'x'), "bounded key")?;
    ok(staged <= 8_192 + 512, "key staging is bounded")?;
    Ok(())
}

#[test]
fn render_limits_are_typed() -> T {
    let (values, roots) = decode(b"[\"abcdef\",1]")?;
    for (name, cap, want) in [("maxOutputSize", 8u64, "maxOutputSize"), ("maxWorkUnits", 0, "maxWorkUnits")] {
        let got = render(&values, &roots, compact(), caps(&[(name, cap)]));
        match got {
            Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) => ok(limit == want, name)?,
            _ => return Err(bad(format!("{name}: no typed limit"))),
        }
    }
    // A refused append stages nothing: the cap is checked on the length it would reach (§7).
    let budget = values.budget();
    let mut out = KChunks::new_in(budget);
    let mut meter = Meter::new(caps(&[("maxOutputSize", 4)]), budget);
    ok(super::emit::put(&mut out, &mut meter, b"12345").is_err() && out.len() == 0, "no staged overflow")?;
    Ok(())
}

/// The S3 recorded cases: the query grammar, the selector rules and the iteration orders.
const S3: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../test/cases/l15a1-s3");
const S4: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../test/cases/l15a1-s4");
const S5: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../test/cases/l15a1-s5");

/// One recorded `jq` script as a shell word list: single quotes group, spaces separate.
fn jq_words(script: &[u8]) -> Vec<Vec<u8>> {
    let (mut words, mut quoted) = (vec![Vec::new()], false);
    for &byte in script {
        match byte {
            b'\'' => quoted = !quoted,
            b' ' if !quoted => words.push(Vec::new()),
            _ => if let Some(word) = words.last_mut() { word.push(byte) },
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

/// The style and the filter of one recorded `jq` step.
fn jq_step(script: &[u8]) -> Result<(Style, Vec<u8>), Bad> {
    let (mut style, mut filter) = (Style::default(), None);
    for word in jq_words(script).iter().skip(1) {
        if word.len() > 1 && word[0] == b'-' && word != b"--tab" {
            for flag in word.iter().skip(1) {
                match flag {
                    b'c' => style.compact = true,
                    b'r' => style.raw = true,
                    b'j' => style.join = true,
                    b'S' => style.sort = true,
                    _ => return Err(bad(format!("unsupported flag {flag}"))),
                }
            }
        } else if word == b"--tab" {
            style.tab = true;
        } else if filter.is_none() {
            filter = Some(word.clone());
        } else {
            return Err(bad(format!("two filters in {}", show(script))));
        }
    }
    Ok((style, filter.unwrap_or_default()))
}

/// Every result of `filter` on the roots of `src`, rendered with `style`.
fn query_bytes(src: &[u8], filter: &[u8], style: Style) -> Result<Vec<u8>, QueryFail> {
    let (mut values, roots) = run(src, JsonMode::Stream, caps(&[]))?;
    let budget = values.budget().clone();
    let mut meter = Meter::new(caps(&[]), &budget);
    let program = parse(filter, &mut values, &mut meter)?;
    let mut eval = Eval::new(&budget);
    let mut bytes = Vec::new();
    for root in roots {
        for value in eval.run(&program, program.root, root, &mut values, &mut meter)?.as_slice() {
            bytes.extend_from_slice(&render(&values, &[*value], style, caps(&[]))?.0);
        }
    }
    Ok(bytes)
}

#[test]
fn recorded_query_cases_replay() -> T {
    let s6 = concat!(env!("CARGO_MANIFEST_DIR"), "/../test/cases/l15a1-s6");
    for case in [
        "19a-bindings", "19b-patterns", "19c-keys", "19d-malformed",
        "19e-pattern-grammar", "20-alternatives", "20b-question-alt", "21-labels", "21b-pipes",
    ] {
        replay_query(s6, case)?;
    }
    for case in [
        "06-grammar-and-error-offsets",
        "07-dot-fields-and-bases",
        "08-index-values-and-context",
        "09-slice-bounds-and-units",
        "10-iterate-and-recurse",
        "11-signs-and-escaped-scalars",
    ] {
        replay_query(S3, case)?;
    }
    for case in [
        "11-pipe-comma-and-grouping",
        "12-array-builder",
        "13-object-builder",
        "14-interpolation-and-escapes",
        "15-builders-slices-and-surrogate-joins",
    ] {
        replay_query(S4, case)?;
    }
    for case in [
        "15a-plus-and-minus",
        "15b-multiply-divide-merge",
        "15c-string-split-and-mixed",
        "16a-equality",
        "16b-ordering",
        "16c-comparison-token-names",
        "17a-booleans-and-alternative",
        "17b-conditionals",
        "18a-try-catch-and-optional",
        "18b-errors-and-unknown-calls",
        "18c-error-payloads-and-edges",
        "19a-interpolation-diagnostics",
        "19c-equality-budget",
        "19d-equality-rules",
        "20a-try-prefix-terms",
        "20b-try-body-nesting",
        "20c-not-bare-term",
        "20d-call-empty-arguments",
        "20e-empty-ignores-arguments",
        "20f-nonfinite-ordering",
        "20g-error-empty-detail",
        "20h-if-and-chain-diagnostics",
        "20i-negated-if-term",
        "20j-signed-calls",
    ] {
        replay_query(S5, case)?;
    }
    Ok(())
}

/// Replays one S3 case: each step's stdin goes through the filter and the flags of its script and the
/// bytes, the diagnostic and the status must match the recording.
fn replay_query(dir: &str, case: &str) -> T {
    let mut cases = Doc::load(&format!("{dir}/{case}.case.json"))?;
    let mut snaps = Doc::load(&format!("{dir}/{case}.snap.json"))?;
    let steps = cases.list("steps")?;
    let recorded = snaps.list("steps")?;
    if steps.len() != recorded.len() || steps.is_empty() {
        return Err(bad(format!("{case}: step count")));
    }
    for (index, (step, snap)) in steps.iter().zip(recorded.iter()).enumerate() {
        let script = cases.field(*step, "script").and_then(|v| cases.text(v)).unwrap_or_default();
        let stdin = cases.field(*step, "stdin").and_then(|v| cases.text(v)).unwrap_or_default();
        let want = snaps.field(*snap, "stdout").and_then(|v| snaps.text(v)).unwrap_or_default();
        let stderr = snaps.field(*snap, "stderr").and_then(|v| snaps.text(v)).unwrap_or_default();
        let status = match snaps.field(*snap, "exitCode") {
            Some(Value::Num(code)) => code as i32,
            _ => -1,
        };
        let at = format!("{case} step {index}");
        let (style, filter) = jq_step(&script)?;
        match query_bytes(&stdin, &filter, style) {
            Ok(bytes) => {
                ok(bytes == want, &format!("{at}: {} != {}", show(&bytes), show(&want)))?;
                ok(stderr.is_empty() && status == 0, &format!("{at}: recorded failure"))?;
            }
            Err(fail) => {
                let detail = match fail {
                    QueryFail::Parse(text) => text.as_slice().to_vec(),
                    QueryFail::Raise(text, _) => text.as_slice().to_vec(),
                    QueryFail::Fail(_) => return Err(bad(format!("{at}: terminal failure"))),
                };
                // A name the library does not carry is the compile diagnostic, not a runtime one (§5.5).
                let (label, code) = if detail.starts_with(b"Unknown function: ") {
                    (b"jq: error: ".as_slice(), 3)
                } else {
                    (b"jq: parse error: ".as_slice(), 5)
                };
                let mut expected = label.to_vec();
                expected.extend_from_slice(&detail);
                expected.push(b'\n');
                ok(stderr == expected, &format!("{at}: {} != {}", show(&stderr), show(&expected)))?;
                ok(status == code, &format!("{at}: status {status}"))?;
            }
        }
    }
    Ok(())
}

#[test]
fn query_comparisons() -> T {
    ok(query_of(b"1", b". == 1") == Ok(b"true\n".to_vec()), "numbers compare by value")?;
    ok(query_of(b"{\"b\":2,\"a\":1}", br#". == {"a":1,"b":2}"#) == Ok(b"false\n".to_vec()), "property order is part of the value")?;
    ok(query_of(b"1", b"1e400 == null") == Ok(b"true\n".to_vec()), "a nonfinite number reads as null")?;
    ok(query_of(b"1", b"1 != 1.0") == Ok(b"false\n".to_vec()), "1 and 1.0 are equal")?;
    ok(query_of(b"\"a\"", b". < \"b\"") == Ok(b"true\n".to_vec()), "texts order by UTF-16 unit")?;
    let pair = br#"{"a":[1],"b":{"x":1}}"#;
    ok(query_of(pair, b".a <= .b") == Ok(b"true\n".to_vec()), "mixed types act as equal")?;
    ok(query_of(pair, b".a > .b") == Ok(b"false\n".to_vec()), "mixed types are not greater")?;
    ok(query_of(b"1", b"1<2<3") == Err(b"Unexpected token LT at position 3".to_vec()), "one comparison per level")?;
    ok(query_of(b"1", b"1 == 2 == 3") == Err(b"Unexpected token EQ at position 7".to_vec()), "the second comparison")?;
    ok(query_of(b"1", b"1 < 2 == true") == Err(b"Unexpected token EQ at position 6".to_vec()), "a mixed chain")?;
    ok(query_of(b"[1,2]", b".[] < .[]") == Ok(b"false\ntrue\nfalse\nfalse\n".to_vec()), "pairs are left-major")?;
    ok(query_of(b"1", b"1 < 2 | . == true") == Ok(b"true\n".to_vec()), "a comparison leaves through the pipe")?;
    Ok(())
}

/// The alternative operator (§5.4): every truthy left result, or the right side once when there is
/// none, with a fallback that binds looser than every arithmetic operator.
#[test]
fn query_alternative() -> T {
    ok(query_of(b"null", b"null // 1") == Ok(b"1\n".to_vec()), "the fallback runs without a truthy left")?;
    ok(query_of(b"null", b"false // 1") == Ok(b"1\n".to_vec()), "false falls back")?;
    ok(query_of(b"null", b"0 // 1") == Ok(b"0\n".to_vec()), "zero is truthy")?;
    ok(query_of(b"null", b"(1,2) // 3") == Ok(b"1\n2\n".to_vec()), "every truthy left result")?;
    ok(query_of(b"null", b"(null,false,1) // 9") == Ok(b"1\n".to_vec()), "the falsey left results are dropped")?;
    ok(query_of(b"null", b"empty // 3") == Ok(b"3\n".to_vec()), "an empty left side falls back")?;
    ok(query_of(b"null", b"1 // 2 // 3") == Ok(b"1\n".to_vec()), "the ladder keeps the first truth")?;
    ok(query_of(b"null", b"1 + 1 // 2") == Ok(b"2\n".to_vec()), "the fallback binds loosest")?;
    ok(query_of(b"null", b"1 //") == Err(b"Unexpected token EOF at position 4".to_vec()), "a missing fallback")?;
    Ok(())
}

/// The boolean ops of §5.4: `and` and `or` short-circuit per left result and answer one boolean per
/// right-hand result, and a keyword after a space is still an operator where `.and` is a field.
#[test]
fn query_boolean_policy() -> T {
    ok(query_of(b"true", b". and false") == Ok(b"false\n".to_vec()), "and answers the right truth")?;
    ok(query_of(b"true", b". and true") == Ok(b"true\n".to_vec()), "a keyword after a space is the operator")?;
    ok(query_of(b"{\"and\":1}", b".and") == Ok(b"1\n".to_vec()), "an adjacent word after a dot is the field")?;
    ok(query_of(b"true", b". or false") == Ok(b"true\n".to_vec()), "or settles on a truthy left")?;
    ok(query_of(b"0", b". and \"x\"") == Ok(b"true\n".to_vec()), "zero is truthy")?;
    ok(query_of(b"1", b"false and (1/0)") == Ok(b"false\n".to_vec()), "and short-circuits")?;
    ok(query_of(b"1", b"true or (1/0)") == Ok(b"true\n".to_vec()), "or short-circuits")?;
    ok(query_of(b"1", b"true or false and false") == Ok(b"true\n".to_vec()), "and binds tighter than or")?;
    let zero = b"number (1) and number (0) cannot be divided because the divisor is zero";
    ok(query_of(b"1", b"true and (1/0)") == Err(zero.to_vec()), "and runs the right side")?;
    ok(query_of(b"[1,false,2]", b".[] and true") == Ok(b"true\nfalse\ntrue\n".to_vec()), "one boolean per left result")?;
    ok(query_of(b"[0,null,false]", b".[] or false") == Ok(b"true\nfalse\nfalse\n".to_vec()), "or answers every left result")?;
    ok(query_of(b"null", b"true and") == Err(b"Unexpected token EOF at position 8".to_vec()), "a missing right side")?;
    ok(query_of(b"null", b"true and and") == Err(b"Unexpected token AND at position 9".to_vec()), "a keyword starts no term")?;
    Ok(())
}

/// The calls of §5.5 in this slice: `not`, and the diagnostic an unknown name reports.
#[test]
fn query_calls_and_unknown() -> T {
    ok(query_of(b"null", b"not") == Ok(b"true\n".to_vec()), "not negates null")?;
    ok(query_of(b"0", b"not") == Ok(b"false\n".to_vec()), "not negates a truthy value")?;
    ok(query_of(b"1", b"true | not") == Ok(b"false\n".to_vec()), "not reads the pipe's value")?;
    ok(query_of(b"null", b"null // not") == Ok(b"true\n".to_vec()), "not is a term of its level")?;
    ok(query_of(b"null", b"nosuchfn") == Err(b"Unknown function: nosuchfn".to_vec()), "an unknown call")?;
    ok(query_of(b"null", b"x | length") == Err(b"Unknown function: x".to_vec()), "the name the source spells")?;
    Ok(())
}

/// The conditionals of §5.4: one branch per condition result, and an `if` without `else` answers the
/// input for a falsey condition.
#[test]
fn query_conditionals() -> T {
    ok(query_of(b"true", b"if . then 1 else 2 end") == Ok(b"1\n".to_vec()), "the truthy branch")?;
    ok(query_of(b"false", b"if . then 1 else 2 end") == Ok(b"2\n".to_vec()), "the falsey branch")?;
    ok(query_of(b"[]", b"if . then 1 end") == Ok(b"1\n".to_vec()), "an empty array is truthy")?;
    ok(query_of(b"false", b"if . then 1 end") == Ok(b"false\n".to_vec()), "no else answers the input")?;
    ok(query_of(b"3", b"if . == 1 then \"a\" elif . == 2 then \"b\" end") == Ok(b"3\n".to_vec()), "an elif chain")?;
    ok(query_of(b"2", b"if . == 1 then \"a\" elif . == 2 then \"b\" else \"c\" end") == Ok(b"\"b\"\n".to_vec()), "the second condition")?;
    ok(query_of(b"null", b"if (true,false) then 1 else 2 end") == Ok(b"1\n2\n".to_vec()), "one branch per condition result")?;
    ok(query_of(b"null", b"if empty then 1 else 2 end") == Ok(Vec::new()), "no condition answers nothing")?;
    ok(query_of(b"1", b"if . then . else . + 1 end") == Ok(b"1\n".to_vec()), "a branch reads the if's input")?;
    ok(query_of(b"false", b"[if . then 1 end]") == Ok(b"[false]\n".to_vec()), "an if is a term of a builder")?;
    ok(query_of(b"true", b"if . then 1 else 2 end + 1") == Ok(b"2\n".to_vec()), "the group closes before the operator")?;
    ok(query_of(b"true", b"1 + if . then 1 else 2 end") == Ok(b"2\n".to_vec()), "an if is a right operand")?;
    ok(query_of(b"null", b"if . then 1") == Err(b"Expected 'end' at position 11, got EOF".to_vec()), "the missing end")?;
    ok(query_of(b"null", b"if . then else end") == Err(b"Unexpected token ELSE at position 10".to_vec()), "an empty branch")?;
    ok(query_of(b"null", b"then 1 end") == Err(b"Unexpected token THEN at position 0".to_vec()), "a keyword without if")?;
    Ok(())
}

/// `error` (§5.5): the argument it raises, the input without one, and the text its diagnostic spells.
#[test]
fn query_errors() -> T {
    ok(query_of(b"\"boom\"", b"error") == Err(b"boom".to_vec()), "a bare error raises the input")?;
    ok(query_of(b"null", b"error(\"x\")") == Err(b"x".to_vec()), "a text raises its own bytes")?;
    ok(query_of(b"null", b"error(1)") == Err(b"1".to_vec()), "a number spells its compact form")?;
    ok(query_of(b"null", br#"error({"a":1})"#) == Err(br#"{"a":1}"#.to_vec()), "an object spells its JSON")?;
    ok(query_of(b"null", b"error(empty)") == Err(Vec::new()), "no argument result spells no detail")?;
    ok(query_of(b"null", b"try error(empty) catch .") == Ok(b"null\n".to_vec()), "and raises a null payload")?;
    ok(query_of(b"null", b"error()") == Err(b"null".to_vec()), "the empty argument list raises the input")?;
    ok(query_of(b"null", b"error(1,2)") == Err(b"1".to_vec()), "the first argument result raises")?;
    ok(query_of(b"null", b"error(.)") == Err(b"null".to_vec()), "the argument reads the input")?;
    ok(query_of(b"null", b"\"Unknown function: x\" | error") == Err(b"Unknown function: x".to_vec()), "a raised name")?;
    Ok(())
}

/// The diagnostic text of one query over `src`, or the bytes it printed.
fn query_of(src: &[u8], filter: &[u8]) -> Result<Vec<u8>, Vec<u8>> {
    query_bytes(src, filter, compact()).map_err(|fail| match fail {
        QueryFail::Parse(detail) => detail.as_slice().to_vec(),
        QueryFail::Raise(text, _) => text.as_slice().to_vec(),
        _ => b"<failure>".to_vec(),
    })
}

/// Every result of `filter` over the roots of `src` under `set`, rendered compactly, or the failure.
fn query_limited(src: &[u8], filter: &[u8], set: Caps) -> Result<Vec<u8>, QueryFail> {
    let (mut values, roots) = run(src, JsonMode::Stream, caps(&[]))?;
    let budget = values.budget().clone();
    let mut meter = Meter::new(set, &budget);
    let program = parse(filter, &mut values, &mut meter)?;
    let mut eval = Eval::new(&budget);
    let mut bytes = Vec::new();
    for root in roots {
        for value in eval.run(&program, program.root, root, &mut values, &mut meter)?.as_slice() {
            bytes.extend_from_slice(&render(&values, &[*value], compact(), set)?.0);
        }
    }
    Ok(bytes)
}

#[test]
fn query_selectors_and_slices() -> T {
    ok(query_of(b"5", b".a") == Err(b"Cannot index number with string \"a\"".to_vec()), "field on a number")?;
    ok(query_of(b"[[1]]", b".a") == Err(b"Cannot index array with string \"a\"".to_vec()), "field on an array")?;
    ok(query_of(b"5", b".[\"x\"]") == Ok(b"null\n".to_vec()), "index of a scalar is null")?;
    ok(query_of(b"[1,2]", b".[true]") == Ok(b"null\n".to_vec()), "boolean index of an array is null")?;
    ok(query_of(b"[7,8,9]", b".[-9]") == Ok(b"null\n".to_vec()), "past the end is null")?;
    ok(query_of(b"[7,8,9]", b".[2.9]") == Ok(b"9\n".to_vec()), "index truncates")?;
    ok(query_of(b"[0,1,2,3]", b".[2:1]") == Ok(b"[]\n".to_vec()), "an inverted slice is empty")?;
    ok(query_of("\"a\u{1f600}b\"".as_bytes(), b".[2:4]") == Ok(b"\"\\ude00b\"\n".to_vec()), "astral units slice")?;
    ok(query_of("\"\u{1f600}b\"".as_bytes(), b".[0:1]") == Ok(b"\"\\ud83d\"\n".to_vec()), "a slice cuts the lead half")?;
    ok(query_of("\"\u{1f600}b\"".as_bytes(), b".[:1]") == Ok(b"\"\\ud83d\"\n".to_vec()), "an omitted start cuts the lead half")?;
    ok(query_of("\"\u{1f600}b\"".as_bytes(), b".[1:2]") == Ok(b"\"\\ude00\"\n".to_vec()), "a slice cuts the trail half")?;
    ok(query_of("\"\u{1f600}b\"".as_bytes(), b".[0:2]") == Ok("\"\u{1f600}\"\n".as_bytes().to_vec()), "a whole pair stays whole")?;
    ok(query_of(b"5", b".[]") == Ok(Vec::new()), "iteration of a scalar is empty")?;
    ok(query_of(b"{\"2\":\"a\",\"1\":\"b\"}", b"..") == Ok(b"{\"1\":\"b\",\"2\":\"a\"}\n\"b\"\n\"a\"\n".to_vec()), "preorder")?;
    ok(query_of(b"1", b"1e+") == Ok(b"null\n".to_vec()), "a malformed exponent is nonfinite")?;
    ok(query_of(b"1", b"# only a comment") == Err(b"Unexpected token EOF at position 16".to_vec()), "comment to EOF")?;
    Ok(())
}

#[test]
fn query_composition_and_builders() -> T {
    ok(query_of(b"7", b"1,2|3") == Ok(b"3\n3\n".to_vec()), "a comma binds tighter than a pipe")?;
    ok(query_of(b"1", b"(1,2)|(3,4)") == Ok(b"3\n4\n3\n4\n".to_vec()), "a pipe fans out both sides")?;
    ok(query_of(b"1", b"[1,2|3]") == Ok(b"[3,3]\n".to_vec()), "a pipe inside a builder")?;
    ok(query_of(b"1", b"[1,2],[3]") == Ok(b"[1,2]\n[3]\n".to_vec()), "a comma of builders")?;
    ok(query_of(br#"{"a":1,"b":2}"#, br#"[.a,.b]"#) == Ok(b"[1,2]\n".to_vec()), "a builder of selectors")?;
    ok(query_of(b"1", b"[]") == Ok(b"[]\n".to_vec()), "an empty array")?;
    ok(query_of(b"1", b"{}") == Ok(b"{}\n".to_vec()), "an empty object")?;
    let product = br#"{"a":1,"b":3}
{"a":1,"b":4}
{"a":2,"b":3}
{"a":2,"b":4}
"#;
    ok(query_of(b"1", b"{a:(1,2),b:(3,4)}") == Ok(product.to_vec()), "the last stream varies fastest")?;
    ok(query_of(b"1", b"{a:1|2}") == Ok(b"{\"a\":2}\n".to_vec()), "a pipe in a value stays in the value")?;
    ok(query_of(br#"{"a":5,"true":6}"#, b"{a,true}") == Ok(b"{\"a\":5,\"true\":6}\n".to_vec()), "shorthand names")?;
    ok(query_of(b"1", b"true") == Ok(b"true\n".to_vec()), "a bare name is a literal")?;
    ok(query_of(b"1", b"(1):2") == Err(b"Unexpected token COLON at position 3".to_vec()), "a colon outside a builder")?;
    ok(query_of(b"1", b"{(1):2}") == Err(b"Cannot use number (1) as object key".to_vec()), "a scalar key")?;
    ok(query_of(br#"{"a":1}"#, b"{(.a):2}") == Err(b"Cannot use number (1) as object key".to_vec()), "a computed key")?;
    ok(query_of(b"1", b"{(.a)}") == Err(b"Expected ':' at position 5, got RBRACE".to_vec()), "shorthand needs a name")?;
    ok(query_of(b"1", b"[1,]") == Err(b"Unexpected token RBRACKET at position 3".to_vec()), "a trailing comma")?;
    Ok(())
}

#[test]
fn query_interpolations() -> T {
    ok(query_of(b"1", br#""\(1)""#) == Ok(b"\"1\"\n".to_vec()), "a number")?;
    ok(query_of(b"1", br#""a\(1,2)b""#) == Ok(b"\"a12b\"\n".to_vec()), "every result, no separator")?;
    ok(query_of(b"1", br#""\({"a":1})""#) == Ok(b"\"{\\\"a\\\":1}\"\n".to_vec()), "a container is compact")?;
    ok(query_of(br#"{"a":[1,2]}"#, br#""\(.a)""#) == Ok(b"\"[1,2]\"\n".to_vec()), "a selector result")?;
    ok(query_of(b"1", br#""\(empty)""#) == Ok(b"\"\"\n".to_vec()), "an empty stream breaks the join")?;
    ok(query_of(b"1", br#""\(1)-\(2)""#) == Ok(b"\"1-2\"\n".to_vec()), "two interpolations")?;
    ok(query_of(b"1", br#""a\n\(1)""#) == Ok(b"\"a\\n1\"\n".to_vec()), "escapes before an interpolation")?;
    let halves: &[u8] = b"[\"\\ud83d\",\"\\ude00\"]";
    ok(query_of(halves, br#""\(.[0])\(.[1])""#) == Ok("\"\u{1f600}\"\n".as_bytes().to_vec()), "a split pair joins")?;
    ok(query_of(halves, br#""\(.[])""#) == Ok("\"\u{1f600}\"\n".as_bytes().to_vec()), "a split pair joins across the stream")?;
    ok(query_of(halves, br#""\(.[0])-\(.[1])""#) == Ok(b"\"\\ud83d-\\ude00\"\n".to_vec()), "a separator keeps the halves apart")?;
    Ok(())
}

#[test]
fn builder_nesting_is_iterative() -> T {
    let mut filter = Vec::new();
    filter.extend(std::iter::repeat(b'[').take(4_000));
    filter.push(b'.');
    filter.extend(std::iter::repeat(b']').take(4_000));
    let deep = caps(&[("maxQueryDepth", 50_000), ("maxQueryTokens", 100_000)]);
    let (mut values, roots) = decode(b"1")?;
    let budget = values.budget().clone();
    let mut meter = Meter::new(deep, &budget);
    let program = parse(&filter, &mut values, &mut meter).map_err(|_| bad("deep parse"))?;
    let mut eval = Eval::new(&budget);
    let results = eval.run(&program, program.root, roots[0], &mut values, &mut meter).map_err(|_| bad("deep eval"))?;
    ok(results.len() == 1, "one nested array")?;
    let (bytes, _) = render(&values, results.as_slice(), compact(), deep).map_err(|_| bad("deep render"))?;
    ok(bytes.len() == 8_002 && bytes[8_000] == b']' && bytes[8_001] == b'\n', "4k deep builder")
}

#[test]
fn query_is_iterative_and_typed() -> T {
    let mut filter = Vec::new();
    filter.extend(std::iter::repeat(b'(').take(20_000));
    filter.push(b'.');
    filter.extend(std::iter::repeat(b')').take(20_000));
    let deep = caps(&[("maxQueryDepth", 50_000), ("maxQueryTokens", 100_000)]);
    let (mut values, roots) = decode(b"[1]")?;
    let budget = values.budget().clone();
    let mut meter = Meter::new(deep, &budget);
    let program = parse(&filter, &mut values, &mut meter).map_err(|_| bad("deep parse"))?;
    let mut eval = Eval::new(&budget);
    let results = eval.run(&program, program.root, roots[0], &mut values, &mut meter).map_err(|_| bad("deep eval"))?;
    ok(results.len() == 1 && results.as_slice()[0] == roots[0], "20k nested groups parse and evaluate")?;
    for (filter, name, cap) in [(&b"."[..], "maxQueryTokens", 1u64), (b"(((1)))", "maxQueryDepth", 2)] {
        let (mut values, _roots) = decode(b"1")?;
        let budget = values.budget().clone();
        let mut meter = Meter::new(caps(&[(name, cap)]), &budget);
        match parse(filter, &mut values, &mut meter) {
            Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) => ok(limit == name, name)?,
            _ => return Err(bad(format!("{name}: no typed limit"))),
        }
    }
    let (mut values, roots) = decode(b"[[[1]]]")?;
    let budget = values.budget().clone();
    let mut meter = Meter::new(caps(&[("maxJqIterations", 3)]), &budget);
    let program = parse(b"..", &mut values, &mut meter).map_err(|_| bad("recurse parse"))?;
    let mut eval = Eval::new(&budget);
    match eval.run(&program, program.root, roots[0], &mut values, &mut meter) {
        Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) => ok(limit == "maxJqIterations", "iteration"), 
        _ => Err(bad("maxJqIterations: no typed limit")),
    }
}

#[test]
fn query_operator_ladder() -> T {
    ok(query_of(b"1", b"1+2*3") == Ok(b"7\n".to_vec()), "a product binds tighter than a sum")?;
    ok(query_of(b"1", b"2*3+4*5") == Ok(b"26\n".to_vec()), "a sum of products")?;
    ok(query_of(b"1", b"8/2/2") == Ok(b"2\n".to_vec()), "division folds to the left")?;
    ok(query_of(b"1", b"4-1-1") == Ok(b"2\n".to_vec()), "subtraction folds to the left")?;
    ok(query_of(b"1", b"(1+2)*3") == Ok(b"9\n".to_vec()), "a group overrides the ladder")?;
    ok(query_of(b"1", b"1+-2") == Ok(b"-1\n".to_vec()), "a sign after an operator")?;
    ok(query_of(b"1", b"1 - -2") == Ok(b"3\n".to_vec()), "a signed term after a space")?;
    ok(query_of(b"1", b"-1 - 2") == Ok(b"-3\n".to_vec()), "a leading sign stays a sign")?;
    ok(query_of(b"1", b"1+2|3*2") == Ok(b"6\n".to_vec()), "a pipe is weaker than both")?;
    ok(query_of(b"1", b"1+2,3+4") == Ok(b"3\n7\n".to_vec()), "a comma is weaker than both")?;
    ok(query_of(b"1", b"[1+1,2*2]") == Ok(b"[2,4]\n".to_vec()), "a builder holds the folds")?;
    ok(query_of(b"1", b"{a:1+2}") == Ok(b"{\"a\":3}\n".to_vec()), "an entry holds the fold")?;
    ok(query_of(b"1", b"1+2|.") == Ok(b"3\n".to_vec()), "a fold leaves the pipe")?;
    ok(query_of(b"1", b"[1+]") == Err(b"Unexpected token RBRACKET at position 3".to_vec()), "a trailing operator")?;
    ok(query_of(b"1", b"1 +") == Err(b"Unexpected token EOF at position 3".to_vec()), "an operator at EOF")?;
    ok(query_of(b"1", b"1 2") == Err(b"Unexpected token NUMBER at position 2".to_vec()), "two terms")?;
    ok(query_of(b"1", b"{a+}") == Err(b"Expected '}' at position 2, got PLUS".to_vec()), "an operator after a bare key")?;
    ok(query_of(b"1", b"{a-1}") == Err(b"Expected '}' at position 2, got MINUS".to_vec()), "a subtraction after a bare key")?;
    ok(query_of(b"1", b"{a:1,b+}") == Err(b"Expected '}' at position 6, got PLUS".to_vec()), "a bare key after a comma")?;
    ok(query_of(b"1", b"{(1)+1:3}") == Err(b"Expected ':' at position 4, got PLUS".to_vec()), "an operator after a group key")?;
    ok(query_of(b"1", b"{a:1+}") == Err(b"Unexpected token RBRACE at position 5".to_vec()), "a value left open")?;
    Ok(())
}

#[test]
fn query_pairs_are_left_major_and_bounded() -> T {
    ok(query_of(b"1", b"(1,2)+(10,20)") == Ok(b"11\n21\n12\n22\n".to_vec()), "left major")?;
    let nine = b"2\n3\n4\n3\n4\n5\n4\n5\n6\n";
    ok(query_of(b"[1,2,3]", b".[]+.[]") == Ok(nine.to_vec()), "a nine pair product")?;
    ok(query_of(b"1", b"empty+1") == Ok(Vec::new()), "an empty left side")?;
    ok(query_of(b"1", b"1+empty") == Ok(Vec::new()), "an empty right side")?;
    // One iteration per pair: ten by three fits the cap its steps need, ten by ten cannot.
    match pair_product(b"(1,2,3,4,5,6,7,8,9,10)+(1,2,3)", 150) {
        Ok(values) => ok(values.len() == 30, "thirty pairs fit the cap")?,
        Err(_) => return Err(bad("thirty pairs tripped the iteration cap")),
    }
    match pair_product(b"(1,2,3,4,5,6,7,8,9,10)+(1,2,3,4,5,6,7,8,9,10)", 150) {
        Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) => ok(limit == "maxJqIterations", "pair iteration"),
        _ => Err(bad("maxJqIterations: no typed limit on a pair product")),
    }
}

/// The values `filter` produces on `1` under `cap` iterations, decoded with the default limits.
fn pair_product(filter: &[u8], cap: u64) -> Result<KVec<Value>, QueryFail> {
    let (mut values, roots) = run(b"1", JsonMode::Stream, caps(&[]))?;
    let budget = values.budget().clone();
    let mut meter = Meter::new(caps(&[("maxJqIterations", cap)]), &budget);
    let program = parse(filter, &mut values, &mut meter)?;
    let mut eval = Eval::new(&budget);
    eval.run(&program, program.root, roots.first().copied().unwrap_or(Value::Null), &mut values, &mut meter)
}

#[test]
fn query_addition_and_subtraction() -> T {
    ok(query_of(b"1", b"2+1") == Ok(b"3\n".to_vec()), "numbers add")?;
    ok(query_of(b"\"a\"", b". + \"b\"") == Ok(b"\"ab\"\n".to_vec()), "texts concatenate")?;
    ok(query_of(b"[]", b". + []") == Ok(b"[]\n".to_vec()), "arrays concatenate")?;
    ok(query_of(b"{}", b". + {}") == Ok(b"{}\n".to_vec()), "objects merge")?;
    ok(query_of(b"null", b". + null") == Ok(b"null\n".to_vec()), "null plus null stays null")?;
    ok(query_of(b"1", b"null + 1") == Ok(b"1\n".to_vec()), "null is the identity on the left")?;
    ok(query_of(b"1", b"1 + null") == Ok(b"1\n".to_vec()), "null is the identity on the right")?;
    ok(query_of(br#"{"a":1,"b":2}"#, br#". + {"a":9,"c":3}"#) == Ok(b"{\"a\":9,\"b\":2,\"c\":3}\n".to_vec()), "the right entry replaces in place")?;
    ok(query_of(b"\"a\"", b". + 1") == Ok(b"null\n".to_vec()), "text plus number")?;
    ok(query_of(b"[1]", b". + {}") == Ok(b"null\n".to_vec()), "array plus object")?;
    ok(query_of(b"1", b"1e400 + 1") == Ok(b"null\n".to_vec()), "a nonfinite sum is null")?;
    let halves = b"[\"\\ud83d\",\"\\ude00\"]";
    ok(query_of(halves, b".[0] + .[1]") == Ok("\"\u{1f600}\"\n".as_bytes().to_vec()), "a concat joins a split pair")?;
    ok(query_of(halves, b".[0] + .[0]") == Ok(b"\"\\ud83d\\ud83d\"\n".to_vec()), "a lone half stays alone")?;
    ok(query_of(b"[\"\\ud83d\",\"x\"]", b".[0] + .[1]") == Ok(b"\"\\ud83dx\"\n".to_vec()), "a lead half before a byte")?;
    ok(query_of(b"[\"x\",\"\\ude00\"]", b".[0] + .[1]") == Ok(b"\"x\\ude00\"\n".to_vec()), "a trail half after a byte")?;
    ok(query_of(b"5", b". - 2") == Ok(b"3\n".to_vec()), "numbers subtract")?;
    ok(query_of(b"1", b"1 - null") == Ok(b"null\n".to_vec()), "a number minus null")?;
    ok(query_of(b"1", b"null - 1") == Ok(b"null\n".to_vec()), "null minus a number")?;
    ok(query_of(b"[1,2]", b". - \"a\"") == Ok(b"null\n".to_vec()), "an array minus a text")?;
    ok(query_of(b"1", b"1e400 - 1e400") == Ok(b"null\n".to_vec()), "a nonfinite difference is null")?;
    let two_texts = b"string (\"abc\") and string (\"abc\") cannot be subtracted";
    ok(query_of(b"\"abc\"", b". - .") == Err(two_texts.to_vec()), "two texts")?;
    ok(query_of(b"[1,[2],{\"a\":3}]", b". - .") == Ok(b"[]\n".to_vec()), "an array minus itself")?;
    ok(query_of(b"[1,\"[1]\"]", b". - [\"[1]\"]") == Ok(b"[1]\n".to_vec()), "a text is not the array it spells")?;
    ok(query_of(b"[1,2]", b". - [1.0]") == Ok(b"[2]\n".to_vec()), "1 and 1.0 are equal")?;
    let swapped = br#"[{"a":1,"b":2}] - [{"b":2,"a":1}]"#;
    ok(query_of(b"1", swapped) == Ok(b"[{\"a\":1,\"b\":2}]\n".to_vec()), "a key order is part of the value")?;
    let deep = br#"[{"a":{"b":1}},{"a":{"b":1}}] - [{"a":{"b":1}}]"#;
    ok(query_of(b"1", deep) == Ok(b"[]\n".to_vec()), "a deep value is equal")?;
    Ok(())
}

#[test]
fn query_subtraction_is_charged_as_work() -> T {
    // §5.4 asks a metered structural comparison, so the pair it drops costs work and stages nothing:
    // the reference answers `[]` under a four-byte output cap (case 19c).
    let pair = br#"["aaaaaaaaaaaa"] - ["aaaaaaaaaaaa"]"#;
    let stages = caps(&[("maxOutputSize", 4)]);
    let empty = match query_limited(b"null", pair, stages) {
        Ok(bytes) => bytes,
        Err(_) => return Err(bad("the comparison met the output cap")),
    };
    ok(empty == b"[]\n".to_vec(), "a comparison stages no output")?;
    // The compared bytes are charged as work (§7): the cap this twelve-unit pair fits refuses the same
    // comparison over a hundred thousand units, before either side is rendered.
    let work = caps(&[("maxWorkUnits", 40)]);
    let short = match query_limited(b"null", pair, work) {
        Ok(bytes) => bytes,
        Err(_) => return Err(bad("a small pair met the work cap")),
    };
    ok(short == b"[]\n".to_vec(), "a small pair fits the work cap")?;
    let long = format!(r#"["{0}"] - ["{0}"]"#, "a".repeat(100_000));
    match query_limited(b"null", long.as_bytes(), work) {
        Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) => ok(limit == "maxWorkUnits", "compared bytes"),
        _ => Err(bad("maxWorkUnits: the compared bytes were not charged")),
    }
}

#[test]
fn query_multiplication_and_merge() -> T {
    ok(query_of(b"3", b". * 2") == Ok(b"6\n".to_vec()), "numbers multiply")?;
    ok(query_of(b"\"ab\"", b". * 2.9") == Ok(b"\"abab\"\n".to_vec()), "a repetition truncates")?;
    ok(query_of(b"\"ab\"", b". * 0.5") == Ok(b"\"\"\n".to_vec()), "a fraction repeats zero times")?;
    ok(query_of(b"\"ab\"", b". * -0.5") == Ok(b"\"\"\n".to_vec()), "a small negative repeats zero times")?;
    ok(query_of(b"\"ab\"", b". * -1") == Ok(b"null\n".to_vec()), "a negative count is null")?;
    let infinite = b"invalid string repetition count: Infinity";
    ok(query_of(b"\"ab\"", b". * 1e400") == Err(infinite.to_vec()), "an infinite count")?;
    ok(query_of(b"1", b"2 * \"ab\"") == Ok(b"null\n".to_vec()), "the count comes first")?;
    ok(query_of(b"1", b"1e400 * 0") == Ok(b"null\n".to_vec()), "a nonfinite product is null")?;
    ok(query_of(b"{}", b". * {}") == Ok(b"{}\n".to_vec()), "empty objects")?;
    ok(query_of(b"[1]", b". * 2") == Ok(b"null\n".to_vec()), "an array has no product")?;
    ok(query_of(br#"{"a":1}"#, br#". * {"b":2}"#) == Ok(b"{\"a\":1,\"b\":2}\n".to_vec()), "a deep merge adds entries")?;
    ok(query_of(br#"{"a":5}"#, br#". * {"a":{"b":1}}"#) == Ok(b"{\"a\":{\"b\":1}}\n".to_vec()), "a non-object side replaces")?;
    let diff = br#". * {"a":{"y":{"z":3}}}"#;
    ok(query_of(br#"{"a":{"x":1,"y":{"w":0}}}"#, diff) == Ok(b"{\"a\":{\"x\":1,\"y\":{\"w\":0,\"z\":3}}}\n".to_vec()), "both entries recurse")?;
    Ok(())
}

#[test]
fn query_division_and_remainder() -> T {
    ok(query_of(b"1", b"1 / 2") == Ok(b"0.5\n".to_vec()), "numbers divide")?;
    ok(query_of(b"1", b"1 / 1e400") == Ok(b"0\n".to_vec()), "an infinite divisor")?;
    let zero = b"number (1) and number (0) cannot be divided because the divisor is zero";
    ok(query_of(b"1", b"1 / 0") == Err(zero.to_vec()), "a zero divisor")?;
    let signed = b"number (-1) and number (0) cannot be divided because the divisor is zero";
    ok(query_of(b"1", b"-1 / 0") == Err(signed.to_vec()), "a signed dividend")?;
    let nought = b"number (0) and number (0) cannot be divided because the divisor is zero";
    ok(query_of(b"1", b"0 / 0") == Err(nought.to_vec()), "zero over zero")?;
    ok(query_of(b"\"abc\"", b". / \"abc\"") == Ok(b"[\"\",\"\"]\n".to_vec()), "a separator at both ends")?;
    ok(query_of(b"\"abab\"", b". / \"ab\"") == Ok(b"[\"\",\"\",\"\"]\n".to_vec()), "three empty pieces")?;
    ok(query_of(b"\"ab\"", b". / \"abc\"") == Ok(b"[\"ab\"]\n".to_vec()), "a separator longer than the text")?;
    ok(query_of(b"\"abc\"", b". / \"\"") == Ok(b"[\"a\",\"b\",\"c\"]\n".to_vec()), "an empty separator splits every unit")?;
    ok(query_of(b"\"a\"", b". / \"\"") == Ok(b"[\"a\"]\n".to_vec()), "one unit")?;
    let pair = b"[\"\\ud83d\",\"\\ude00\"]\n";
    ok(query_of(b"\"\\ud83d\\ude00\"", b". / \"\"") == Ok(pair.to_vec()), "a pair splits into its halves")?;
    // The separator cuts by UTF-16 unit, so a lone surrogate splits the pair it belongs to; the
    // reference spells the halves it cuts as U+FFFD where §8 V-L15a1-1 keeps them (§5.4).
    let tail = b"[\"\",\"\\ude00\"]\n";
    ok(query_of(b"[\"\\ud83d\\ude00\",\"\\ud83d\"]", b".[0] / .[1]") == Ok(tail.to_vec()), "a high separator cuts")?;
    let head = b"[\"\\ud83d\",\"\"]\n";
    ok(query_of(b"[\"\\ud83d\\ude00\",\"\\ude00\"]", b".[0] / .[1]") == Ok(head.to_vec()), "a low separator cuts")?;
    ok(query_of(b"[\"aaa\",\"aa\"]", b".[0] / .[1]") == Ok(b"[\"\",\"a\"]\n".to_vec()), "the trailing piece")?;
    ok(query_of(b"[1]", b". / 1") == Ok(b"null\n".to_vec()), "only numbers and texts divide")?;
    ok(query_of(b"1", b"-7 % 3") == Ok(b"-1\n".to_vec()), "the sign of the dividend")?;
    ok(query_of(b"1", b"7 % -3") == Ok(b"1\n".to_vec()), "the divisor sign is dropped")?;
    ok(query_of(b"1", b"7.5 % 2") == Ok(b"1.5\n".to_vec()), "a fractional remainder")?;
    ok(query_of(b"1", b"5 % 0.5") == Ok(b"0\n".to_vec()), "an exact divisor leaves nothing")?;
    ok(query_of(b"1", b"1e400 % 2") == Ok(b"0\n".to_vec()), "an infinite dividend")?;
    ok(query_of(b"1", b"2 % 1e400") == Ok(b"2\n".to_vec()), "an infinite divisor")?;
    ok(query_of(b"1", b"-1e400 % 2") == Ok(b"0\n".to_vec()), "a negative infinite dividend")?;
    ok(query_of(b"1", b"1e400 % 1e400") == Ok(b"0\n".to_vec()), "two infinite operands")?;
    let rem = b"number (1) and number (0) cannot be divided (remainder) because the divisor is zero";
    ok(query_of(b"1", b"1 % 0") == Err(rem.to_vec()), "a zero remainder divisor")?;
    let inf = b"number (Infinity) and number (0) cannot be divided (remainder) because the divisor is zero";
    ok(query_of(b"1", b"1e400 % 0") == Err(inf.to_vec()), "a nonfinite dividend")?;
    Ok(())
}


#[test]
fn binding_continuations_resume_once() -> T {
    let filter = br#"7 as $k | (label $b | 9 as $k | break $b),([1],{"x":2}) as [$a] ?// {("x"):$a} | $k+$a"#;
    check_continuations(filter, &[Value::Num(8.0), Value::Num(9.0)])
}

#[test]
fn call_and_fold_continuations() -> T {
    let filter = b"def f(x;y): foreach x as $v (y; .+$v; .); f((1,2,3);4)";
    check_continuations(filter, &[Value::Num(5.0), Value::Num(7.0), Value::Num(10.0)])?;
    let filter = b"def f(x): reduce x as $v (0; .+$v); try f((1,error(2))) catch f((.,3))";
    check_continuations(filter, &[Value::Num(5.0)])
}

fn check_continuations(filter: &[u8], expected: &[Value]) -> T {
    let budget = budget()?;
    let mut values = Values::new_in(&budget);
    let mut meter = Meter::new(caps(&[]), &budget);
    let mut parser = super::query::Parser::new(filter, &values).map_err(|_| bad("parser"))?;
    let paused = parser.poll(&mut values, &mut meter, &mut || true);
    ok(matches!(paused, Ok(None)) && meter.tokens == 0, "no token without fuel")?;
    let mut turns = 0;
    let program = loop {
        turns += 1;
        ok(turns < 500, "parse progress")?;
        let mut fuel = 1;
        let piece = parser.poll(&mut values, &mut meter, &mut || { fuel -= 1; fuel < 0 });
        if let Some(program) = piece.map_err(|_| bad("pattern parse"))? { break program }
    };
    ok(turns > 20, "yield in nested pattern")?;
    let mut eval = Eval::new(&budget);
    eval.begin(program.root, Value::Null);
    let mut turns = 0;
    let result = loop {
        turns += 1;
        ok(turns < 500, "eval progress")?;
        let mut fuel = 1;
        let piece = eval.poll(&program, &mut values, &mut meter, &mut || { fuel -= 1; fuel < 0 });
        if let Some(result) = piece.map_err(|_| bad("pattern eval"))? { break result }
    };
    ok(turns > 20, "yield during evaluation")?;
    ok(result.as_slice() == expected, "stream after resume")?;
    let work = (meter.work, meter.tokens, meter.iterations);
    let mut meter = Meter::new(caps(&[]), &budget);
    let program = parse(filter, &mut values, &mut meter).map_err(|_| bad("uninterrupted parse"))?;
    let whole = eval.run(&program, program.root, Value::Null, &mut values, &mut meter)
        .map_err(|_| bad("uninterrupted evaluation"))?;
    ok(whole.as_slice() == result.as_slice(), "same stream")?;
    ok(work == (meter.work, meter.tokens, meter.iterations), "resuming does not repeat charges")
}

#[test]
fn pattern_alternative_counts_both_tokens() -> T {
    for filter in [b"1 as $x?//$y | $x".as_slice(), b"1 as $x? //$y | $x"] {
        let exact = query_limited(b"null", filter, caps(&[("maxQueryTokens", 9)]));
        ok(matches!(exact, Ok(bytes) if bytes == b"1\n"), "nine tokens including EOF")?;
        let over = query_limited(b"null", filter, caps(&[("maxQueryTokens", 8)]));
        ok(matches!(over, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryTokens", .. }))), "separator token cap")?;
    }
    Ok(())
}

#[test]
fn binding_limits_escape_try() -> T {
    let filter = b"try ((1,2) as $x | $x) catch 0";
    let set = caps(&[("maxQueryElements", 2)]);
    ok(matches!(query_limited(b"null", filter, set), Ok(bytes) if bytes == b"1\n2\n"), "element boundary")?;
    for (name, cap) in [("maxQueryElements", 1), ("maxJqIterations", 5), ("maxWorkUnits", 8)] {
        let result = query_limited(b"null", filter, caps(&[(name, cap)]));
        ok(matches!(result, Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) if limit == name), name)?;
    }
    let slots = b"[] as [$x,$y] | $x";
    let set = caps(&[("maxArrayElements", 2)]);
    ok(matches!(query_limited(b"null", slots, set), Ok(bytes) if bytes == b"null\n"), "pattern width")?;
    let over = query_limited(b"null", slots, caps(&[("maxArrayElements", 1)]));
    ok(matches!(over, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxArrayElements", .. }))), "slot cap")?;
    let deep = "label $a | ".repeat(2000) + "break $a";
    let set = caps(&[("maxQueryDepth", 2000), ("maxQueryTokens", 10000)]);
    ok(matches!(query_limited(b"null", deep.as_bytes(), set), Ok(bytes) if bytes.is_empty()), "deep label")?;
    let over = query_limited(b"null", deep.as_bytes(), caps(&[("maxQueryDepth", 1999)]));
    ok(matches!(over, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryDepth", .. }))), "parse depth")
}

const S7: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../test/cases/l15a1-s7");

#[test]
fn recorded_calls() -> T {
    for case in ["22a-definitions", "22b-syntax", "22c-calls", "23-arguments", "25a-core"] {
        replay_query(S7, case)?;
    }
    Ok(())
}

#[test]
fn environment_roots() -> T {
    let mut cases = Doc::load(&format!("{S7}/25b-environment.case.json"))?;
    let mut snaps = Doc::load(&format!("{S7}/25b-environment.snap.json"))?;
    let recorded = snaps.list("steps")?;
    // Supply the effective environment at the CLI boundary until S10.
    let environments: &[&[u8]] = &[br#"{"private":"local"}"#, br#"{"SCOPED":"command"}"#, b"{}"];
    let steps = cases.list("steps")?;
    ok(steps.len() == environments.len() && recorded.len() == steps.len(), "environment fixtures")?;
    for ((step, snap), env) in steps.into_iter().zip(recorded).zip(environments) {
        let script = cases.field(step, "script").and_then(|v| cases.text(v)).ok_or_else(|| bad("script"))?;
        let filter = script.split(|b| *b == b'\'').nth(1).ok_or_else(|| bad("filter"))?;
        let want = snaps.field(snap, "stdout").and_then(|v| snaps.text(v)).ok_or_else(|| bad("stdout"))?;
        let (mut values, roots) = decode(env)?;
        let Some(Value::Object(id)) = roots.first() else { return Err(bad("env")) };
        let mut meter = Meter::new(caps(&[]), values.budget());
        let program = parse(filter, &mut values, &mut meter).map_err(|_| bad("environment filter"))?;
        let mut eval = Eval::new(values.budget());
        eval.env = Some(*id);
        let stream = eval.run(&program, program.root, Value::Null, &mut values, &mut meter)
            .map_err(|_| bad("environment read"))?;
        let bytes = render(&values, stream.as_slice(), compact(), caps(&[])).map_err(|_| bad("render env"))?.0;
        ok(bytes == want, "effective environment")?;
    }
    Ok(())
}

#[test]
fn call_limits() -> T {
    let filter = b"def f: if .>0 then .-1 | f else . end; try f catch 8";
    let two = caps(&[("maxCallDepth", 2)]);
    ok(matches!(query_limited(b"1", filter, two), Ok(v) if v == b"0\n"), "exact call depth")?;
    let result = query_limited(b"2", filter, two);
    ok(matches!(result, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxCallDepth", .. }))), "call depth")?;
    let set = caps(&[("maxCallDepth", 2048), ("maxQueryDepth", 10000), ("maxJqIterations", 100000)]);
    ok(matches!(query_limited(b"2047", filter, set), Ok(v) if v == b"0\n"), "iterative recursion")
}

#[test]
fn recorded_folds() -> T {
    for case in ["24a-reduce", "24b-foreach", "24c-grammar", "24d-scopes", "24e-empty"] {
        replay_query(S7, case)?;
    }
    Ok(())
}

#[test]
fn call_and_fold_elements() -> T {
    for filter in [
        "def f(x): x; try f((1,2)) catch 0",
        "def f(x;y): x,y; f(1;2)",
        "try (foreach (1,2) as $x (0; $x)) catch 0",
        "try (foreach 1 as $x (0; $x; .,2)) catch 0",
    ] {
        let run = |cap| query_limited(b"null", filter.as_bytes(), caps(&[("maxQueryElements", cap)]));
        ok(matches!(run(2), Ok(v) if v == b"1\n2\n"), filter)?;
        ok(matches!(run(1), Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryElements", .. }))), filter)?;
    }
    for (filter, cap) in [
        ("try select((false,true)) catch 0", 1),
        ("try error((1,2)) catch 0", 1),
        ("try (reduce 1 as $x (0; (1,2))) catch 0", 1),
        ("def f(x;y): 1; try f((1,2);3) catch 0", 2),
    ] {
        let over = query_limited(b"null", filter.as_bytes(), caps(&[("maxQueryElements", cap)]));
        ok(matches!(over, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryElements", .. }))), filter)?;
    }
    Ok(())
}

const S8: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../test/cases/l15a1-s8");

#[test]
fn update_results() -> T {
    replay_query(S8, "26-results")?;
    replay_query(S8, "26b-more")
}

#[test]
fn update_paths() -> T {
    replay_query(S8, "27-paths")?;
    replay_query(S8, "27b-creation")?;
    replay_query(S8, "27c-bounds")
}

#[test]
fn update_compounds() -> T {
    replay_query(S8, "28-compounds")?;
    replay_query(S8, "28b-types")?;
    replay_query(S8, "28c-false")?;
    replay_query(S8, "28d-missing")?;
    replay_query(S8, "28e-collections")
}

#[test]
fn update_precedence() -> T {
    replay_query(S8, "29-shapes")?;
    replay_query(S8, "29b-fallback")?;
    replay_query(S8, "29c-syntax")
}

#[test]
fn update_selectors() -> T {
    replay_query(S8, "30-selectors")?;
    replay_query(S8, "30b-order")?;
    replay_query(S8, "30c-keys")
}

#[test]
fn update_continuations() -> T {
    let filter = br#"{"i":1,"a":[[0,2],[1,3]]} | .a[][.i] *= 4 | .a[][1]"#;
    check_continuations(filter, &[Value::Num(8.0), Value::Num(12.0)])?;
    let filter = br#"{"x":{"3":4,"a":2},"y":{"b":1}} | .[] += {"b":9} | .[].b"#;
    check_continuations(filter, &[Value::Num(9.0), Value::Num(9.0)])?;
    let filter = br#"[1,2,3] | try (.[] |= if .==2 then error(6) else 4 end) catch (.,. + 1)"#;
    check_continuations(filter, &[Value::Num(6.0), Value::Num(7.0)])?;
    let filter = br#"{"a":[1,2],"i":0} | .a += [.i] | .a[40] = 7 | .a[40]"#;
    check_continuations(filter, &[Value::Num(7.0)])
}

#[test]
fn update_limits() -> T {
    let sparse = b"try (.[3] = 7) catch 0";
    for name in ["maxArrayElements", "maxQueryElements"] {
        let exact = query_limited(b"[]", sparse, caps(&[(name, 4)]));
        ok(matches!(exact, Ok(v) if v == b"[null,null,null,7]\n"), "exact sparse cap")?;
        let over = query_limited(b"[]", sparse, caps(&[(name, 3)]));
        ok(matches!(over, Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) if limit == name), name)?;
    }
    for (name, cap) in [("maxJqIterations", 10), ("maxWorkUnits", 40), ("maxArrayElements", 1000)] {
        let over = query_limited(b"null", b"try (.[1000] = 2) catch 0", caps(&[(name, cap)]));
        ok(matches!(over, Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) if limit == name), name)?;
    }
    let over = query_limited(b"{}", b"try (.x = (1,2,3)) catch 0", caps(&[("maxQueryElements", 2)]));
    ok(matches!(over, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryElements", .. }))), "whole rhs")?;
    let over = query_limited(b"{}", b"try (.[1,2,3] = 4) catch 0", caps(&[("maxQueryElements", 2)]));
    ok(matches!(over, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryElements", .. }))), "whole key")
}

#[test]
fn update_depth() -> T {
    let filter = ".x".repeat(2000) + " = 1";
    let exact = caps(&[("maxQueryDepth", 2000), ("maxQueryTokens", 8000)]);
    let result = query_limited(b"{}", filter.as_bytes(), exact);
    ok(matches!(result, Ok(v) if v == b"{\"x\":null}\n"), "walk depth")?;
    let over = query_limited(b"{}", filter.as_bytes(), caps(&[("maxQueryDepth", 1999), ("maxQueryTokens", 8000)]));
    ok(matches!(over, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryDepth", .. }))), "selector depth")?;
    let filter = ". = ".repeat(2000) + "3";
    // Five continuation charges per assignment plus one for the final literal.
    let over = query_limited(b"null", filter.as_bytes(), Caps { iterations: 10_000, ..exact });
    ok(matches!(over, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxJqIterations", .. }))), "iteration cap")?;
    let result = query_limited(b"null", filter.as_bytes(), Caps { iterations: 10_001, ..exact });
    ok(matches!(result, Ok(v) if v == b"3\n"), "right-associated updates")
}

#[test]
fn update_append_bounds() -> T {
    let text = "a".repeat(crate::fiber::BYTE_CHUNK - 1) + "😀";
    let filter = String::from("{s:[\"") + &text + "\"],i:0} | .s[.i] += .s[0] | .s[0] == \""
        + &text + &text + "\"";
    check_continuations(filter.as_bytes(), &[Value::Bool(true)])?;
    let filter = b"try (. += . | 1)";
    for (input, name) in [(&b"[1,2]"[..], "maxArrayElements"), (b"\"xy\"", "maxStringLength")] {
        let exact = query_limited(input, filter, caps(&[(name, 4)]));
        ok(matches!(exact, Ok(v) if v == b"1\n"), name)?;
        let over = query_limited(input, filter, caps(&[(name, 3)]));
        ok(matches!(over, Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) if limit == name), name)?;
    }
    Ok(())
}

const S9: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../test/cases/l15a1-s9");

#[test]
fn path_reads() -> T {
    replay_query(S9, "32-read")
}

#[test]
fn path_writes() -> T {
    replay_query(S9, "32b-write")?;
    replay_query(S9, "32c-containers")
}

#[test]
fn path_shapes() -> T {
    for case in ["31-selectors", "31b-fallback", "31c-iteration", "32d-arguments"] {
        replay_query(S9, case)?;
    }
    Ok(())
}

#[test]
fn path_groups_and_descent() -> T {
    replay_query(S9, "31d-groups")?;
    replay_query(S9, "31e-descent")?;
    replay_query(S9, "31f-prefix")
}

#[test]
fn path_splice_order() -> T {
    let input = b"[[0,1],[2,3],[4,5]]";
    for filter in ["delpaths([[0],[1,0]])", "delpaths([[1,0],[0]])"] {
        ok(query_of(input, filter.as_bytes()) == Ok(b"[[3],[4,5]]\n".to_vec()), filter)?;
    }
    Ok(())
}

#[test]
fn path_deletions() -> T {
    for case in ["33-delete", "33b-splice", "33c-nested", "33d-modes", "33e-groups"] {
        replay_query(S9, case)?;
    }
    Ok(())
}

#[test]
fn path_validation_order() -> T {
    let bad_key = br#"setpath(["constructor",true];error("later"))"#;
    let detail = b"path components must be strings or integers";
    ok(query_of(b"{}", bad_key) == Err(detail.to_vec()), "validate all keys before value")?;
    let wrong_base = br#"setpath([0];error("first"))"#;
    ok(query_of(b"{}", wrong_base) == Err(b"first".to_vec()), "value before container")
}

#[test]
fn path_pipe_inputs() -> T {
    let src = br#"{"a":[{"i":1},2],"i":0}"#;
    for filter in ["del(.a[.i].i)", "del(.a | .[.i] | .i)"] {
        let detail = br#"Cannot index array with string "i""#;
        ok(query_of(src, filter.as_bytes()) == Err(detail.to_vec()), filter)?;
    }
    for (filter, want) in [
        ("del(.a[0] | .[])", r#"{"a":[{"i":1},2],"i":0}"#),
        ("del(.a | .[0] | .[])", r#"{"a":[{},2],"i":0}"#),
        ("del(.a[0].i | .)", r#"{"a":[{"i":1},2],"i":null}"#),
        ("del(. | .a)", r#"{"i":0}"#),
    ] {
        ok(query_of(src, filter.as_bytes()) == Ok((String::from(want) + "\n").into_bytes()), filter)?;
    }
    Ok(())
}

#[test]
fn path_continuations() -> T {
    let f = br#"{"a":[1,2],"b":4} | path(.a | .[],.[1]) | .[1]"#;
    check_continuations(f, &[Value::Num(0.0), Value::Num(1.0), Value::Num(1.0)])?;
    let f = br#"setpath(["a","b",40];7) | getpath(["a","b",40],["a","b",39])"#;
    check_continuations(f, &[Value::Num(7.0), Value::Null])?;
    let f = br#"{"a":[1,2,3,4],"i":1} | del(.a[.i]) | delpaths([["a",-1]]) | .a[]"#;
    check_continuations(f, &[Value::Num(1.0), Value::Num(3.0)])?;
    let f = br#"{"x":1} | try path(.x,.x[.bad]) catch (2,3)"#;
    check_continuations(f, &[Value::Num(2.0), Value::Num(3.0)])
}

#[test]
fn path_budgets() -> T {
    for (name, cap) in [("maxArrayElements", 4), ("maxQueryElements", 5)] {
        let filter = b"try setpath([3];9) catch 0";
        let run = |n| query_limited(b"null", filter, caps(&[(name, n)]));
        ok(matches!(run(cap), Ok(v) if v == b"[null,null,null,9]\n"), "sparse boundary")?;
        ok(matches!(run(cap - 1), Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) if limit == name), name)?;
    }
    for index in ["-1", "1.5", "1e400", "100000000000"] {
        let filter = String::from("try setpath([") + index + "];error(1)) catch 2";
        let over = query_limited(b"null", filter.as_bytes(), caps(&[("maxArrayElements", 4)]));
        ok(matches!(over, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxArrayElements", .. }))), index)?;
    }
    for (name, cap) in [("maxJqIterations", 50), ("maxWorkUnits", 150)] {
        let over = query_limited(b"null", b"try setpath([400];1) catch 2", caps(&[(name, cap)]));
        ok(matches!(over, Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) if limit == name), name)?;
    }
    let filter = String::from("path(") + &".x".repeat(2000) + ") | .[1999]";
    let run = |n| query_limited(b"{}", filter.as_bytes(), caps(&[("maxQueryDepth", n), ("maxQueryTokens", 8000)]));
    ok(matches!(run(2001), Ok(v) if v == b"\"x\"\n"), "deep iterative path")?;
    ok(matches!(run(2000), Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryDepth", .. }))), "path depth")
}

#[test]
fn path_descent_limits() -> T {
    let f = br#"{"a":[[1],[],[2,3]]} | path(.a | ..,.[0]) | .[1]"#;
    check_continuations(f, &[Value::Null, Value::Num(0.0), Value::Num(0.0), Value::Num(1.0),
        Value::Num(2.0), Value::Num(2.0), Value::Num(2.0), Value::Num(0.0)])?;
    let run = |name, n| query_limited(b"[[[1]]]", b"try path(..) catch 0", caps(&[(name, n)]));
    for (name, cap) in [("maxArrayElements", 3), ("maxQueryElements", 6), ("maxQueryDepth", 4)] {
        ok(matches!(run(name, cap), Ok(v) if v == b"[]\n[0]\n[0,0]\n[0,0,0]\n"), name)?;
        ok(matches!(run(name, cap - 1), Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) if limit == name), name)?;
    }
    Ok(())
}

#[test]
fn sorted_keys_keep_the_original_object_and_text_ids() -> T {
    let budget = budget()?;
    {
        let mut values = Values::new_in(&budget);
        let object = values.try_object().map_err(|_| bad("object"))?;
        let mut keys = KVec::new_in(&budget);
        let mut meter = Meter::new(caps(&[]), &budget);
        let mut expected = Vec::new();
        // Cross several tree splits and both even and odd heap boundaries.
        for n in 0..73 {
            let prefix = ["a", "😀", "\u{e000}"][n % 3];
            let text = format!("{}{}", prefix, (n * 31) % 73);
            let units = text.encode_utf16().count() as u32;
            let key = values.try_text(text.as_bytes(), units).map_err(|_| bad("intern"))?;
            values.try_set(object, key, Value::Null).map_err(|_| bad("set"))?;
            let same = values.try_text(text.as_bytes(), units).map_err(|_| bad("re-intern"))?;
            ok(key == same, "text ID changed")?;
            values.try_set(object, same, Value::Bool(true)).map_err(|_| bad("replace"))?;
            expected.push(text);
            values.keys_view(object, true, &mut keys, &mut meter).map_err(|_| bad("sort"))?;
            let mut sorted = expected.clone();
            sorted.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            ok(keys.iter().map(|k| values.text(*k)).eq(sorted.iter().map(String::as_bytes)), "sorted")?;
        }
        values.keys_in_order(object, &mut keys, &mut meter).map_err(|_| bad("order"))?;
        ok(keys.iter().map(|k| values.text(*k)).eq(expected.iter().map(String::as_bytes)), "order")?;
        for &key in keys.iter() {
            ok(values.object_get(object, key) == Some(Value::Bool(true)), "replacement")?;
        }
    }
    ok(budget.used() == 0 && budget.ref_count() == 1, "retained key storage or handle")
}
