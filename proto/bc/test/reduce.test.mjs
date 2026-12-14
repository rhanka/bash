// The exit gate of lot BC-2b (7.2), first part: `node --test` on hand-built modules shows that the
// reducer of 5.2 steps 3 to 7 cuts an area at the leaders that never ran, keeps the functions outside it,
// gives the results of the original for a map taken from a run, applies the pin list, stores the cut id in
// its diagnostic twin, adds the retention construct, builds a valid stub and bounds the closure rule. The
// modules are assembled from bytes by `module.mjs`; every leader below is derived by hand.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { parseWasm } from "../../../tools/wasm-sections.mjs";
import { coverageImage, readMap, unionMap } from "../tools/coverage.mjs";
import { instrument } from "../tools/instrument.mjs";
import { AREAS, areaOf, closure, MAX_PINS, MAX_REPETITIONS, reduce, relative, retention, RETENTION, stub } from "../tools/reduce.mjs";
import { payload, sections } from "../tools/wasm-write.mjs";
import { body, module, section, str, u, vec } from "./module.mjs";

const instance = (bytes) => new WebAssembly.Instance(new WebAssembly.Module(bytes), {});
const entry = (bytes) => {
  const f = parseWasm(bytes).functions[0];
  return [...bytes.subarray(f.bodyStart, f.bodyEnd)];
};
/** The payload of one section of a module, as bytes. */
const part = (bytes, id) => {
  const s = sections(bytes).find((x) => x.id === id);
  return s ? [...payload(bytes, s)] : [];
};
/** The name section: one function-name subsection, `[[index, name], ...]`. */
const nameSection = (entries) => {
  const sub = vec(entries.map(([i, n]) => [...u(i), ...str(n)]));
  return section(0, [...str("name"), 0x01, ...u(sub.length), ...sub]);
};
/** One module of `codes` (`(i32)->i32`), exported under `exports`, with `named` function names. */
const funcs = (codes, exports, named) =>
  module([section(1, vec(codes.map(() => [0x60, 1, 0x7f, 1, 0x7f]))), section(3, vec(codes.map(() => [0x00]))),
    nameSection(named), section(7, vec(exports.map(([n, i]) => [...str(n), 0x00, ...u(i)]))),
    section(10, vec(codes.map((code) => body([], code))))]);

// `pick(n)`: a block whose body returns 7 for n >= 3, else n + 1; only a branch out of the block reaches
// the `9` after it. Five leaders, at offsets 0 (the body), 2 (the block body), 9 (the then arm), 13
// (after the if end) and 20 (after the block end), relative to the first instruction; the three arms
// close at 12 (if), 19 (block) and 22 (function).
const PICK = [0x02, 0x40, 0x20, 0x00, 0x41, 0x03, 0x4f, 0x04, 0x40, 0x41, 0x07, 0x0f, 0x0b,
  0x20, 0x00, 0x41, 0x01, 0x6a, 0x0f, 0x0b, 0x41, 0x09, 0x0b];
const KEEP = [0x20, 0x00, 0x0b];
const FIBER = "sentropic_bash_kernel::fiber::";
const PICK_MOD = funcs([PICK], [["pick", 0]], [[0, `${FIBER}pick`]]);
const NAMED_MOD = funcs([PICK, KEEP], [["pick", 0], ["keep", 1]], [[0, `${FIBER}pick`], [1, "sentropic_bash_kernel::cmd::keep"]]);
// `scan(n)`: return 5 without touching the tail, which only a taken `br_if` reaches. Three leaders: the
// body, the block body and the tail after the block end.
const SCAN = [0x02, 0x40, 0x20, 0x00, 0x0d, 0x00, 0x41, 0x05, 0x0f, 0x0b, 0x41, 0x09, 0x0b];
const SCAN_MOD = funcs([SCAN], [["scan", 0]], [[0, `${FIBER}scan`]]);

test("the areas of 5.2 read a demangled name, and their prefixes are frozen in the branch file", () => {
  const branch = readFileSync(fileURLToPath(new URL("../../../BRANCH.md", import.meta.url)), "utf8");
  for (const area of AREAS) for (const p of area.prefixes) assert.ok(branch.includes(p), `${area.name}: ${p} not in BRANCH.md`);
  assert.equal(areaOf(`${FIBER}alpha`), "A_old");
  assert.equal(areaOf(`${FIBER}sh2::Vm::run`), "A_new");
  assert.equal(areaOf(`${FIBER}sh2::prog::Routine::step`), "A_prog");
  assert.equal(areaOf("sentropic_bash_kernel::cmd::cat::Cat::poll"), "A_cmd");
  assert.equal(areaOf("sentropic_bash_kernel::regex::Parser::next"), "A_eng");
  assert.equal(areaOf("sentropic_bash_kernel::glue::call"), "A_abi");
  assert.equal(areaOf("core::str::<impl str>::len"), null);
  // A qualified method belongs to the path of its implementing type, as the branch file states.
  assert.equal(areaOf("<sentropic_bash_kernel::fiber::Probe as sentropic_bash_kernel::cmd::CmdFrame>::resume"), "A_old");
  assert.equal(relative("<sentropic_bash_kernel::core::X as a::b>::m"), "core::X as a::b>::m");
  // R is every function outside A_old and A_new, sorted: the commands, the engines, the ABI, core.
  const functions = parseWasm(NAMED_MOD).functions;
  assert.deepEqual(retention(functions), [1], "only the command function is outside A_old and A_new");
});

test("a sequence is cut from its first leader that never ran up to its closing end or else", () => {
  const nothing = reduce(PICK_MOD, { area: "A_old", ran: {} });
  // Nothing ran: the root cut takes the whole body, so the nested sequences are inside it.
  assert.deepEqual(nothing.cuts.map((c) => c.ordinal), [0]);
  assert.deepEqual(entry(nothing.bytes), [0x00, 0x00, 0x0b], "locals, one unreachable, the closing end");
  assert.equal(WebAssembly.validate(nothing.bytes), true);
  assert.throws(() => instance(nothing.bytes).exports.pick(1), WebAssembly.RuntimeError);
  // The body and the block body ran: the then arm, the block tail and the root tail go, each up to its
  // own closing token, which stays in place.
  const partial = reduce(NAMED_MOD, { area: "A_old", ran: { [`${FIBER}pick`]: [0, 1] } });
  assert.deepEqual(partial.cuts.map((c) => c.ordinal), [2, 3, 4]);
  assert.deepEqual(entry(partial.bytes), [0x00, 0x02, 0x40, 0x20, 0x00, 0x41, 0x03, 0x4f, 0x04, 0x40,
    0x00, 0x0b, 0x00, 0x0b, 0x00, 0x0b], "each arm is `unreachable` and every end is kept");
  assert.equal(WebAssembly.validate(partial.bytes), true);
  // A function outside the area keeps its bytes; the reduced one traps where the cut removed a path.
  const kept = instance(partial.bytes);
  assert.equal(kept.exports.keep(4), 4);
  assert.throws(() => kept.exports.pick(1), WebAssembly.RuntimeError);
});

test("a pinned leader joins the map, and the cut moves to the next leader", () => {
  const ran = { [`${FIBER}pick`]: [0, 1] };
  const pinned = reduce(NAMED_MOD, { area: "A_old", ran, pins: [{ function: `${FIBER}pick`, ordinal: 2, cause: "nondeterministic" }] });
  assert.deepEqual(pinned.cuts.map((c) => c.ordinal), [3, 4], "the then arm is kept whole");
  assert.equal(WebAssembly.validate(pinned.bytes), true);
  assert.throws(() => instance(pinned.bytes).exports.pick(1), WebAssembly.RuntimeError);
});

test("a map taken from a run gives a module that keeps the results of the original", () => {
  const traced = instrument(SCAN_MOD);
  // n = 0 leaves the tail after the block end untouched; n = 1 would take the branch and reach it.
  const ran = [0].reduce((map, n) => {
    const inst = instance(traced.bytes);
    inst.exports.scan(n);
    return unionMap(map, readMap(coverageImage(inst, traced.meta), traced.table));
  }, {});
  const reduced = reduce(SCAN_MOD, { area: "A_old", ran });
  // Only the tail after the block end never ran: the cut leaves one `unreachable` in front of the end.
  assert.deepEqual(reduced.cuts.map((c) => c.ordinal), [2]);
  assert.deepEqual(entry(reduced.bytes), [0x00, 0x02, 0x40, 0x20, 0x00, 0x0d, 0x00, 0x41, 0x05, 0x0f, 0x0b, 0x00, 0x0b]);
  assert.equal(WebAssembly.validate(reduced.bytes), true);
  const after = instance(reduced.bytes);
  for (const n of [0]) assert.equal(after.exports.scan(n), instance(SCAN_MOD).exports.scan(n), `scan(${n})`);
});

test("the diagnostic twin stores the identifier of the cut it reaches", () => {
  const traced = instrument(PICK_MOD, { mode: "both" });
  const reduced = reduce(traced.bytes, { area: "A_old", ran: {}, diagnostic: { memory: traced.meta.mapMemory } });
  assert.equal(reduced.cuts.length, 1);
  const inst = instance(reduced.bytes);
  assert.throws(() => inst.exports.pick(3), WebAssembly.RuntimeError);
  assert.equal(coverageImage(inst, traced.meta)[0], reduced.cuts[0].id, "the identifier at address 0");
});

test("the retention construct is one construct, identical byte for byte in every module", () => {
  const keep = retention(parseWasm(NAMED_MOD).functions);
  const one = reduce(NAMED_MOD, { area: "A_old", ran: { [`${FIBER}pick`]: [0, 1, 2, 3, 4] }, retain: keep });
  const two = reduce(NAMED_MOD, { area: "A_prog", ran: {}, retain: keep });
  assert.equal(WebAssembly.validate(one.bytes), true);
  const exports = WebAssembly.Module.exports(new WebAssembly.Module(one.bytes));
  assert.ok(exports.some((e) => e.name === RETENTION && e.kind === "table"), "the retention table is exported");
  assert.equal(instance(one.bytes).exports[RETENTION].length, keep.length);
  // The construct depends on R alone: the same bytes in a module reduced with another map.
  for (const id of [4, 7, 9]) assert.deepEqual(part(one.bytes, id), part(two.bytes, id), `section ${id}`);
  assert.deepEqual(one.cuts.length, 0, "a complete map leaves no cut");
});

test("the stub is a valid module with the retention set, and the closure rule is bounded", () => {
  const keep = retention(parseWasm(NAMED_MOD).functions);
  const stubbed = stub(NAMED_MOD, { area: "A_old", retain: keep });
  assert.equal(WebAssembly.validate(stubbed.bytes), true);
  assert.doesNotThrow(() => instance(stubbed.bytes));
  assert.ok(WebAssembly.Module.exports(new WebAssembly.Module(stubbed.bytes)).some((e) => e.name === RETENTION));
  assert.throws(() => instance(stubbed.bytes).exports.pick(1), WebAssembly.RuntimeError);
  const pins = (n) => Array.from({ length: n }, (_, i) => ({ function: "f", ordinal: i, cause: "c" }));
  assert.equal(closure({ pins: pins(MAX_PINS), repetitions: MAX_REPETITIONS }).valid, true);
  assert.deepEqual(closure({ pins: pins(MAX_PINS + 1) }), { valid: false, reason: `${MAX_PINS + 1} pinned leaders, at most ${MAX_PINS}` });
  assert.equal(closure({ pins: [], repetitions: MAX_REPETITIONS + 1 }).valid, false);
});
