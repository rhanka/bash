// The exit gate of lot BC-2a (7.2): `node --test` on hand-built modules shows that the instrumented
// module is valid, gives the results of the original and gives exact counts, in coverage mode, in
// counting mode and in both. The modules are assembled from bytes by `module.mjs`, so the gate needs no
// toolchain and no kernel build. Every expectation below is derived by hand from the control flow; a
// leader is named by its offset in the expression, as `scanExpr` reports it.
import assert from "node:assert/strict";
import { test } from "node:test";
import { coverageImage, readMap, readWork, unionMap } from "../tools/coverage.mjs";
import { instrument } from "../tools/instrument.mjs";
import { s as sleb } from "../tools/wasm-write.mjs";
import { body, module, section, str, vec } from "./module.mjs";

const instance = (bytes) => new WebAssembly.Instance(new WebAssembly.Module(bytes), {});
const ordinal = (result, offset) => result.table.find((l) => l.offset === offset).ordinal;
const ordinals = (result, offsets) => offsets.map((off) => ordinal(result, off)).sort((a, b) => a - b);
/** One module with one (i32)->i32 function of `code`, exported under `name`, plus `extra` sections. */
const func = (name, code, locals = [], extra = []) =>
  module([section(1, vec([[0x60, 1, 0x7f, 1, 0x7f]])), section(3, vec([[0x00]])), ...extra,
    section(7, vec([[...str(name), 0x00, 0x00]])), section(10, vec([body(locals, code)])),]);

// `sumTo(n)` with two i32 locals, i and acc: a block, a loop, an if/else arm. Eight leaders, in this
// order: the body, the block, the loop, the then arm, the else arm, the join after the if, the block end
// (reached by no path) and the exit at offset 91.
const SUM = [0x41, 0x00, 0x21, 0x01, 0x41, 0x00, 0x21, 0x02, // i = 0, acc = 0
  0x02, 0x40, 0x03, 0x40, // block, loop
  0x20, 0x01, 0x20, 0x00, 0x4e, 0x0d, 0x01, // i >= n -> br_if 1
  0x20, 0x01, 0x41, 0x01, 0x71, 0x04, 0x40, // i & 1 -> if
  0x20, 0x02, 0x20, 0x01, 0x6a, 0x21, 0x02, 0x05, 0x20, 0x02, 0x20, 0x01, 0x6b, 0x21, 0x02, // acc +- i
  0x0b, 0x20, 0x01, 0x41, 0x01, 0x6a, 0x21, 0x01, 0x0c, 0x00, 0x0b, 0x0b, // i += 1, br 0, ends
  0x20, 0x02, 0x0b]; // acc, end
const SUM_MOD = func("sumTo", SUM, [[2, 0x7f]]);

// `fill(n)` fills (0, 7, n) and reads byte 0; `copy(n)` fills (1024, 9, n), copies it to (0, 1024, n) and
// reads byte 0. One leader each, one page of memory 0, and three bulk lengths to charge.
const FILL = [0x41, 0x00, 0x41, 0x07, 0x20, 0x00, 0xfc, 0x0b, 0x00, 0x41, 0x00, 0x2d, 0x00, 0x00, 0x0b];
const COPY = [0x41, 0x80, 0x08, 0x41, 0x09, 0x20, 0x00, 0xfc, 0x0b, 0x00, // fill(1024, 9, n)
  0x41, 0x00, 0x41, 0x80, 0x08, 0x20, 0x00, 0xfc, 0x0a, 0x00, 0x00, // copy(0, 1024, n)
  0x41, 0x00, 0x2d, 0x00, 0x00, 0x0b]; // load8_u(0), end
const BULK_MOD = module([section(1, vec([[0x60, 1, 0x7f, 1, 0x7f]])), section(3, vec([[0x00], [0x00]])),
  section(5, vec([[0x00, 1]])),
  section(7, vec([[...str("mem"), 0x02, 0x00], [...str("fill"), 0x00, 0x00], [...str("copy"), 0x00, 0x01]])),
  section(10, vec([body([], FILL), body([], COPY)])),]);

// `pick(n)`: three nested blocks and a br_table of two labels; each arm returns a constant.
const PICK = [0x02, 0x40, 0x02, 0x40, 0x02, 0x40, 0x20, 0x00, 0x0e, 0x02, 0x00, 0x01, 0x02, 0x0b,
  0x41, 0x0a, 0x0f, 0x0b, 0x41, 0x14, 0x0f, 0x0b, 0x41, 0x1e, 0x0b];
const PICK_MOD = func("pick", PICK);

test("every mode keeps the module valid and gives the results of the original", () => {
  const cases = [[SUM_MOD, "sumTo", [0, 1, 2, 3, 4, 17]], [BULK_MOD, "fill", [0, 255, 511, 512, 4096]],
    [BULK_MOD, "copy", [0, 300, 1024]], [PICK_MOD, "pick", [0, 1, 2, 9]]];
  for (const [mod, fn, inputs] of cases) {
    for (const mode of ["coverage", "count", "both"]) {
      const result = instrument(mod, { mode });
      assert.equal(WebAssembly.validate(result.bytes), true, `${mode} validity`);
      // One fresh original per input: a bulk call leaves bytes in memory 0, and both sides must start
      // from the same state for the comparison to be about the instrumentation alone.
      for (const n of inputs) assert.equal(instance(result.bytes).exports[fn](n), instance(mod).exports[fn](n), `${mode} ${fn}(${n})`);
    }
  }
});

test("coverage mode marks exactly the leaders that ran", () => {
  const result = instrument(SUM_MOD);
  assert.equal(result.meta.leaders, 8);
  assert.deepEqual(result.table.map((l) => l.offset), [38, 48, 50, 64, 72, 80, 90, 91], "the leaders of `sumTo`");
  const ran = (n) => {
    const inst = instance(result.bytes);
    inst.exports.sumTo(n);
    return Object.values(readMap(coverageImage(inst, result.meta), result.table))[0];
  };
  // n = 3 runs the then arm once (i = 1) and the else arm twice (i = 0, 2); offset 90 is the block end,
  // which no path reaches, because br_if 1 leaves the block and nothing falls out of the loop.
  assert.deepEqual(ran(3), ordinals(result, [38, 48, 50, 64, 72, 80, 91]));
  assert.deepEqual(ran(0), ordinals(result, [38, 48, 50, 91]));
  const pick = instrument(PICK_MOD);
  const arm = (n) => {
    const inst = instance(pick.bytes);
    inst.exports.pick(n);
    return Object.values(readMap(coverageImage(inst, pick.meta), pick.table))[0];
  };
  assert.deepEqual([arm(0), arm(1), arm(9)], [[0, 1, 2, 3, 4], [0, 1, 2, 3, 5], [0, 1, 2, 3, 6]]);
});

test("counting mode gives the exact native work of a call", () => {
  const sum = instrument(SUM_MOD, { mode: "count" });
  const sumTo = instance(sum.bytes);
  for (const [n, ticks] of [[0, 4], [1, 7], [2, 10], [3, 13], [4, 16]]) {
    const before = readWork(sumTo, sum.meta);
    sumTo.exports.sumTo(n);
    assert.equal(readWork(sumTo, sum.meta) - before, BigInt(ticks), `sumTo(${n})`);
  }
  // One leader per call, plus the length divided by 256 of each bulk instruction: fill(511) is 1 + 1,
  // fill(512) is 1 + 2, and copy(300) charges its fill and its copy, 1 + 1 + 1.
  const bulk = instrument(BULK_MOD, { mode: "count" });
  const inst = instance(bulk.bytes);
  for (const [fn, n, ticks] of [["fill", 255, 1], ["fill", 511, 2], ["fill", 512, 3], ["copy", 300, 3], ["copy", 1024, 9]]) {
    const before = readWork(inst, bulk.meta);
    inst.exports[fn](n);
    assert.equal(readWork(inst, bulk.meta) - before, BigInt(ticks), `${fn}(${n})`);
  }
});

test("instrumentation imports nothing, moves no function and leaves memory 0 alone", () => {
  const result = instrument(BULK_MOD, { mode: "both" });
  const before = new WebAssembly.Module(BULK_MOD);
  const after = new WebAssembly.Module(result.bytes);
  assert.deepEqual(WebAssembly.Module.imports(after), WebAssembly.Module.imports(before));
  assert.deepEqual(WebAssembly.Module.exports(after).slice(0, 3), WebAssembly.Module.exports(before));
  assert.deepEqual(WebAssembly.Module.exports(after).slice(3).map((e) => e.name), ["bc_map", "bc_work"]);
  const images = [BULK_MOD, result.bytes].map((bytes) => {
    const inst = instance(bytes);
    inst.exports.fill(512);
    inst.exports.copy(300);
    return [...new Uint8Array(inst.exports.mem.buffer).subarray(0, 2048)];
  });
  assert.deepEqual(images[1], images[0]);
});

test("the map reader keys by function name and ordinal, and unions runs", () => {
  const result = instrument(SUM_MOD);
  const inst = instance(result.bytes);
  inst.exports.sumTo(3);
  const first = readMap(coverageImage(inst, result.meta), result.table);
  assert.deepEqual(Object.keys(first), ["[export] sumTo"]);
  assert.deepEqual(unionMap(first, {}), first);
  assert.deepEqual(unionMap({ a: [3, 1], b: [1, 2] }, { a: [2] }), { a: [1, 2, 3], b: [1, 2] });
  assert.deepEqual(readMap(new Uint8Array(65536), result.table), {});
});

test("an opcode the scan does not know aborts the tool", () => {
  const bad = module([section(1, vec([[0x60, 0, 0]])), section(3, vec([[0x00]])), section(10, vec([body([], [0xfb, 0x0b])]))]);
  assert.throws(() => instrument(bad), /unknown wasm opcode 0xfb/);
  assert.throws(() => instrument(SUM_MOD, { mode: "trace" }), /mode must be one of/);
});

// 34 guards `if (1) { acc = i }`: every arm and every join is a leader, so the module has more leaders
// than a seven-bit immediate holds and the identifiers of the last ones are 64 or more. Their store used
// to be a ULEB, which `i32.const` reads as a negative address (BC-2b).
const guarded = (width) => {
  const code = [0x41, 0x00, 0x21, 0x00]; // acc = 0
  for (let i = 0; i < width; i++) code.push(0x41, 0x01, 0x04, 0x40, 0x41, i, 0x21, 0x00, 0x0b);
  code.push(0x20, 0x00, 0x0b); // acc
  return code;
};
const GUARDED_MOD = func("guarded", guarded(34), [[1, 0x7f]]);

test("an identifier of 64 or more is a signed immediate and stays addressable", () => {
  assert.deepEqual(sleb(64), [0xc0, 0x00], "the signed immediate of 64");
  const result = instrument(GUARDED_MOD);
  assert.ok(result.table.length > 64, `leaders: ${result.table.length}`);
  assert.equal(WebAssembly.validate(result.bytes), true);
  const inst = instance(result.bytes);
  assert.equal(inst.exports.guarded(0), instance(GUARDED_MOD).exports.guarded(0));
  const marked = Object.values(readMap(coverageImage(inst, result.meta), result.table))[0];
  assert.equal(Math.max(...marked), result.table.length - 1, "the last leader ran and was marked");
});
