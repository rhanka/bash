//! Native fuel-invariance and limit tests for JQB PR 1 builtins (zero R4 panic sites).
use super::super::super::{parse, Caps, Eval, JsonMode, Meter, Next, QueryFail, Reader, Style, Values, Writer};
use crate::fiber::Fail;
use crate::limits::Resolved;
use crate::mem::{Budget, KChunks, LimitId};

type T = Result<(), String>;

fn render_all(filter: &[u8], json: &[u8], yields_every: usize, set: &[(&str, u64)]) -> Result<Vec<u8>, QueryFail> {
    crate::mem::testing::reset(1 << 30);
    let budget = Budget::root(LimitId(40), 1 << 40).map_err(|e| QueryFail::Fail(Fail::Mem(e)))?;
    let mut lim = Resolved::of_profile(0);
    for &(k, v) in set { lim.set(k, v); }
    let mut values = Values::new_in(&budget);
    let mut meter = Meter::new(Caps::of_limits(&lim), &budget);
    let mut reader = Reader::new(json, JsonMode::Single, &budget)?;
    let input = match reader.next(&mut values, &mut meter)? { Next::Item(v) => v, Next::End => super::super::super::Value::Null };
    let prog = parse(filter, &mut values, &mut meter)?;
    let mut eval = Eval::new(&budget);
    eval.begin(prog.root, input);
    let mut ticks = 0usize;
    let results = loop {
        if let Some(r) = eval.poll(&prog, &mut values, &mut meter, &mut || {
            ticks += 1;
            yields_every > 0 && ticks % (yields_every * 2) == 1
        })? { break r; }
    };
    let mut out = KChunks::new_in(&budget);
    let mut writer = Writer::new(Style { compact: true, ..Style::default() }, &budget);
    for &v in results.as_slice() {
        while let Next::Item(()) = writer.poll(v, &values, &mut meter, &mut out)? {}
    }
    let mut bytes = Vec::new();
    for c in out.chunks() { bytes.extend_from_slice(c); }
    Ok(bytes)
}

#[test]
fn fuel_invariance_and_limits() -> T {
    let cases: &[(&[u8], &[u8], &[u8])] = &[
        (b"[has(\"a\",\"b\"), has(empty)]", b"{\"a\":1,\"b\":2}", b"[true,false]\n"),
        (b"[flatten(null), flatten(true), flatten(\"2\"), flatten([2])]", b"[[1,[2]]]", b"[[[1,[2]]],[1,[2]],[1,2],[1,2]]\n"),
        (b"[.[] | type] | reverse | join(\",\") | split(\",\")", b"[null,1,\"a\"]", b"[\"string\",\"number\",\"null\"]\n"),
        (b"to_entries | from_entries | keys", b"{\"b\":1,\"a\":2}", b"[\"a\",\"b\"]\n"),
        (b"[add,add(1,2),add(empty),add(true),([{\"k\":null,\"v\":1}]|from_entries)]", b"[1,2,3]", b"[6,3,null,null,{\"null\":1}]\n"),
        (b"reverse", b"\"a\xf0\x9f\x98\x80b\"", b"\"b\\ude00\\ud83da\"\n"),
    ];
    for &(filter, json, want) in cases {
        let fast = render_all(filter, json, 0, &[]).map_err(|_| format!("fast failed: {}", String::from_utf8_lossy(filter)))?;
        let slow = render_all(filter, json, 1, &[]).map_err(|_| format!("slow failed: {}", String::from_utf8_lossy(filter)))?;
        if fast != want || slow != want {
            return Err(format!("mismatch for {}: fast={:?} slow={:?} want={:?}",
                String::from_utf8_lossy(filter), fast, slow, want));
        }
    }
    let lim = render_all(b"flatten", b"[[[[[[[[[[1]]]]]]]]]]", 0, &[("maxQueryDepth", 4)]);
    if !matches!(lim, Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryDepth", .. }))) {
        return Err("expected maxQueryDepth limit on flatten".into());
    }
    Ok(())
}
