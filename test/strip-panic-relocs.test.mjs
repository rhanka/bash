import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { repoRoot, scratch } from "./helpers.mjs";
import { toolBin } from "../tools/lib.mjs";
import { demangle } from "../tools/wasm-sections.mjs";
import { ABORT_PASSES, HELPER_RE, analyze, stripPanicData, stubHelpers, survivingAddresses } from "../tools/strip-panic-relocs.mjs";

// A tiny linker: functions are lists of bytes and { type, sym } relocated immediates.
const BASE = 1024;
const leb = (n) => { const o = []; do { const x = n & 0x7f; n >>>= 7; o.push(n ? x | 0x80 : x); } while (n); return o; };
const pad5 = (n) => [0, 7, 14, 21].map((s) => ((n >> s) & 0x7f) | 0x80).concat((n >> 28) & 0x7f);
const str = (s) => [...leb(Buffer.byteLength(s)), ...Buffer.from(s)];
const vec = (items) => [...leb(items.length), ...items.flat()];
const section = (id, bytes) => [id, ...leb(bytes.length), ...bytes];
const custom = (name, bytes) => section(0, [...str(name), ...bytes]);
const legacy = (path) => "_ZN" + path.split("::").map((p) => p.length + p).join("") + "17h0123456789abcdefE";

const CONST = 0x41, CALL = 0x10, GET = 0x20, SET = 0x21, TEE = 0x22, END = 0x0b, UNREACHABLE = 0x00, GLOBAL = 0x23, DROP = 0x1a, LOAD8 = 0x2d, ADD = 0x6a;
const addr = (sym, type = 4) => [CONST, { type, sym }];
const call = (sym) => [CALL, { type: 0, sym }];
const TAIL = 0x12, TAIL_INDIRECT = 0x13, SUB = 0x6b, MUL = 0x6c;
const tail = (sym) => [TAIL, { type: 0, sym }];
const PANIC = legacy("core::panicking::panic");
const TYPES = [[0, 0], [1, 0], [2, 0], [0, 1], [2, 1], [1, 1]]; // [params, results], all i32

/** funcs: { name, type, code, locals, exported }; symbols: [name, offset, size]; relocs: [offset, symbol];
 * globals: { name, mut, init }; elements: the functions of the table, from index 1. */
function link({ funcs, bytes, symbols, relocs = [], globals = [], elements = [], offset = [CONST, 0x80, 0x08], tableIndex, tamper = {} }) {
  const data = Buffer.from(bytes), dataAt = new Map(symbols.map(([n, o]) => [n, BASE + o]));
  const named = globals.filter((g) => g.name);
  const all = [...funcs.map((f) => f.name), ...symbols.map(([n]) => n), ...named.map((g) => g.name)];
  if (tableIndex !== undefined) all.push("dispatch");
  const codeRelocs = [], code = [...leb(funcs.length)];
  for (const f of funcs) {
    const body = f.locals ? [1, ...leb(f.locals), 0x7f] : [0], marks = [];
    for (const x of [...f.code.flat(Infinity), END]) {
      if (typeof x === "number") { body.push(x); continue; }
      marks.push([body.length + (x.shift ?? 0), x]);
      body.push(...pad5(x.value ?? (x.type === 0 ? funcs.findIndex((g) => g.name === x.sym) : dataAt.get(x.sym))));
    }
    const size = leb(body.length);
    for (const [at, x] of marks) codeRelocs.push([x.type, ...leb(code.length + size.length + at), ...leb(x.index ?? all.indexOf(x.sym)), ...([3, 4, 11].includes(x.type) ? [0] : [])]);
    code.push(...size, ...body);
  }
  const head = [...leb(1), 0x00, ...offset, END, ...leb(data.length)];
  const dataRelocs = relocs.map(([off, sym]) => { data.writeUInt32LE(dataAt.get(sym), off); return [5, ...leb(head.length + off), ...leb(all.indexOf(sym)), 0]; });
  const codeAt = 4 + (globals.length ? 1 : 0) + (elements.length ? 2 : 0); // index of the code section
  const table = vec([
    ...funcs.map((f, i) => [0, 0, ...leb(i), ...str(f.name)]),
    ...symbols.map(([n, o, size]) => [1, 0, ...str(n), 0, ...leb(o), ...leb(size)]),
    ...named.map((g) => [2, 0, ...leb(globals.indexOf(g)), ...str(g.name)]),
    ...(tableIndex === undefined ? [] : [[5, 0, ...leb(tableIndex), ...str("dispatch")]]),
  ]);
  const parts = {
    type: section(1, vec(TYPES.map(([p, r]) => [0x60, ...vec(Array(p).fill([0x7f])), ...vec(Array(r).fill([0x7f]))]))),
    function: section(3, vec(funcs.map((f) => [f.type]))),
    table: elements.length ? section(4, [1, 0x70, 0, ...leb(elements.length + 1)]) : [],
    memory: section(5, [1, 0, 1]),
    global: globals.length ? section(6, vec(globals.map((g) => [0x7f, g.mut ? 1 : 0, ...(g.expr ?? [CONST, ...pad5(g.init)]), END]))) : [],
    export: section(7, vec([[...str("memory"), 2, 0], ...funcs.flatMap((f, i) => (f.exported ? [[...str(f.exported), 0, i]] : []))])),
    element: elements.length ? section(9, [1, 0, CONST, 1, END, ...vec(elements.map((n) => [funcs.findIndex((f) => f.name === n)]))]) : [],
    code: section(10, code),
    data: section(11, [...head, ...data]),
    linking: custom("linking", [2, 8, ...leb(table.length), ...table]),
    relocCode: custom("reloc.CODE", [codeAt, ...vec(codeRelocs)]),
    relocData: custom("reloc.DATA", [codeAt + 1, ...vec(dataRelocs)]),
    name: custom("name", []),
    ...tamper,
  };
  return Buffer.from([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0, ...Object.values(parts).flat()]);
}

// Layout: path "src/a.rs" 0..8, Location 8..24, text "keep" 24..28, pointer table 28..32.
const SYMBOLS = [["path", 0, 8], ["loc", 8, 16], ["keep", 24, 4], ["table", 28, 4]];
const bytes = () => { const b = Buffer.alloc(32); b.write("src/a.rs", 0); b.writeUInt32LE(8, 12); b.writeUInt32LE(7, 16); b.writeUInt32LE(3, 20); b.write("keep", 24); return b; };
const helper = { name: PANIC, type: 1, code: [GET, 0, DROP, UNREACHABLE] };
const keepReader = { name: "read_keep", type: 3, exported: "keep", code: [addr("keep"), LOAD8, 0, 0] };
const panics = { name: "panics", type: 0, exported: "panics", code: [addr("loc"), call(PANIC), UNREACHABLE] };
const program = (more = {}) => ({ funcs: [helper, keepReader, panics, ...(more.funcs ?? [])], bytes: bytes(), symbols: more.symbols ?? SYMBOLS, relocs: more.relocs ?? [[8, "path"], [28, "keep"]], tamper: more.tamper });
const DEAD = [[BASE, BASE + 24]];
const user = (code, extra = {}) => ({ funcs: [{ name: "user", type: 3, exported: "user", code, ...extra }] });
const ranges = (more) => analyze(link(program(more))).ranges;
const identity = (wasm) => wasm;

const reader = { name: "read_path", type: 3, code: [addr("path"), LOAD8, 0, 0] };
const entry = (code) => ({ name: "entry", type: 3, exported: "entry", code });
const dispatch = (index = 3) => [CONST, 1, TAIL_INDIRECT, { type: 6, index, value: 3 }, { type: 20, sym: "dispatch", value: 0 }];
const indirectModule = (code, tableIndex = 0) => link({
  ...program({ funcs: [reader, entry(code)] }), elements: [reader.name], tableIndex,
});

test("tail calls keep a string read only by their target, including padded indices", () => {
  const direct = link(program({ funcs: [reader, entry(tail(reader.name))] }));
  for (const input of [direct, indirectModule(dispatch()), indirectModule([CONST, 1, TAIL_INDIRECT, 3, 0])]) {
    assert.deepEqual(analyze(input).ranges, [[BASE + 8, BASE + 24]]);
    const { wasm, stats } = stripPanicData(input, dropOperands);
    assert.equal(stats.bytes.zeroed, 16);
    assert.equal(new WebAssembly.Instance(new WebAssembly.Module(wasm)).exports.entry(), "s".charCodeAt(0));
  }
});

test("a tail return before unreachable disqualifies a panic helper", () => {
  const target = { name: "returns", type: 0, code: [] };
  for (const code of [tail(target.name), [CONST, 1, TAIL_INDIRECT, 0, 0]]) {
    const candidate = { ...helper, code: [code, UNREACHABLE] };
    const input = link({ ...program(), funcs: [candidate, target, panics], elements: [target.name] });
    assert.throws(() => analyze(input), /panic helper .* can return/);
  }
});

test("only proven unread arguments of a direct tail call are dead", () => {
  const forward = { name: "forward", type: 1, code: [GET, 0, tail(PANIC)] };
  const caller = { ...panics, code: [addr("loc"), tail(forward.name)] };
  const run = (f) => analyze(link({ ...program(), funcs: [helper, caller, f] })).ranges;
  assert.deepEqual(run(forward), DEAD);
  assert.deepEqual(run({ ...forward, code: [GET, 0, LOAD8, 0, 0, DROP, forward.code] }), []);
});

test("tail call relocations reject missing direct targets and function, type or table drift", () => {
  const direct = (operand) => analyze(link(program({ funcs: [reader, entry([TAIL, operand])] })));
  assert.throws(() => direct(3), /call without a relocation/);
  assert.throws(() => direct({ type: 0, sym: reader.name, value: 1 }), /wrong function index/);
  assert.throws(() => analyze(indirectModule(dispatch(0))), /wrong type index/);
  assert.throws(() => analyze(indirectModule(dispatch(), 1)), /wrong indirect call table index/);
  assert.throws(() => analyze(indirectModule([CONST, 1, TAIL_INDIRECT, 3, { type: 6, index: 0, value: 0 }])), /wrong indirect call table/);
  assert.throws(() => analyze(indirectModule([CONST, 1, TAIL_INDIRECT, { type: 0, sym: reader.name }, 0])), /wrong relocation/);
  // The type is valid, but the relocation points into its padding.
  const misplaced = indirectModule([CONST, 1, TAIL_INDIRECT, { type: 6, index: 0, value: 3, shift: 1 }, 0]);
  assert.throws(() => analyze(misplaced), /not on an immediate/);
  for (const args of [[6, 0], [3, 1]]) {
    assert.throws(() => analyze(indirectModule([CONST, 1, TAIL_INDIRECT, ...args])), /index out of range/);
  }
});

test("malformed tail calls and unknown instructions fail even in dead code or an empty audit", () => {
  const bad = [0x80, 0x80, 0x80, 0x80, 0x10];
  for (const code of [[TAIL], [TAIL, bad], [TAIL, 99], [TAIL_INDIRECT, 0], [TAIL_INDIRECT, bad, 0],
    [TAIL_INDIRECT, 0, bad], [TAIL_INDIRECT, 0, ...Array(5).fill(0x80)], [0xff], [0xfc, 99]]) {
    const input = link(program({ funcs: [{ name: "unused", type: 0, code }] }));
    for (const check of [analyze, (b) => survivingAddresses(b, [])]) {
      assert.throws(() => check(input), /invalid u32|malformed function|index out of range|unsupported opcode/);
    }
  }
});

test("extended offsets agree across relocations, zeroing, global roots and the final audit", () => {
  // (31 + 2) * 32 - 32 = 1024
  const offset = [CONST, 31, CONST, 2, ADD, CONST, 32, MUL, CONST, 32, SUB];
  const p = { ...program(), offset };
  assert.deepEqual(analyze(link(p)).ranges, DEAD);
  const { wasm } = stripPanicData(link(p), dropOperands);
  const { memory, keep } = new WebAssembly.Instance(new WebAssembly.Module(wasm)).exports;
  assert.equal(keep(), "k".charCodeAt(0));
  assert.deepEqual([...new Uint8Array(memory.buffer, BASE, 24)], Array(24).fill(0));
  const rooted = link({ ...p, globals: [{ expr: [...offset, CONST, 8, ADD] }] });
  assert.deepEqual(analyze(rooted).ranges, []);
  assert.ok(survivingAddresses(rooted, DEAD).includes(BASE + 8));
  assert.throws(() => analyze(link({ ...p, offset: [...offset, CONST, 1, ADD] })), /is stale/);
});

test("constant addresses reject intermediate wrap, segment overflow and malformed expressions", () => {
  const minusOne = [CONST, 0x7f];
  for (const offset of [[...minusOne, CONST, 1, ADD, CONST, ...pad5(BASE), ADD],
    [CONST, 0, CONST, 1, SUB], [...minusOne, ...minusOne, MUL], minusOne]) {
    assert.throws(() => analyze(link({ ...program(), offset })), /address overflow/);
  }
  for (const offset of [[], [CONST, 1, SUB], [CONST, 1, CONST, 2], [CONST, 1, 0xff],
    [CONST, 1, GLOBAL, 0, ADD], [CONST, 0x80, 0x80, 0x80, 0x80, 8]]) {
    assert.throws(() => analyze(link({ ...program(), offset })), /constant expression|invalid i32/);
  }
});

test("(a) an unreferenced panic Location and its path are zeroed, neighbours are not", () => {
  const plan = analyze(link(program()));
  assert.deepEqual(plan.ranges, DEAD);
  assert.deepEqual([...plan.stubs.values()], ["core::panicking::panic"]);
  assert.equal(plan.stats.bytes.panicCallOnly, 24);
  const m = analyzeData(stripPanicData(link(program()), dropOperands).wasm);
  assert.equal(m.toString("latin1", 0, 24), "\0".repeat(24));
  assert.equal(m.toString("latin1", 24, 28), "keep");
});

test("data referenced only by the helper itself is zeroed and counted apart", () => {
  const chatty = { ...helper, code: [addr("path"), DROP, UNREACHABLE] };
  const p = program();
  const { ranges: r, stats } = analyze(link({ ...p, funcs: [chatty, ...p.funcs.slice(1)] }));
  assert.deepEqual(r, DEAD);
  assert.deepEqual([stats.bytes.panicHelperOnly, stats.bytes.panicCallOnly, stats.bytes.both], [0, 16, 8]);
});

test("(b) a path used by a live function is kept, its dead Location is not", () => {
  const plan = analyze(link(program(user([addr("path"), LOAD8, 0, 0]))));
  assert.deepEqual(plan.ranges, [[BASE + 8, BASE + 24]]);
  assert.equal(plan.stats.bytes.skippedLive, 8);
  assert.equal(plan.stats.skippedLiveSymbols, 1);
});

test("(b) a path or a Location reached through reloc.DATA from live data is kept", () => {
  const viaTable = user([addr("table"), LOAD8, 0, 0]);
  assert.deepEqual(ranges({ ...viaTable, relocs: [[8, "path"], [28, "path"]] }), [[BASE + 8, BASE + 24]]);
  assert.deepEqual(ranges({ ...viaTable, relocs: [[8, "path"], [28, "loc"]] }), []);
});

test("data that no relocation targets, and what it points to, is never zeroed", () => {
  assert.deepEqual(ranges({ relocs: [[8, "path"], [28, "loc"]] }), []);
});

test("(c) missing, malformed, stale or unsupported relocation data fails closed", () => {
  const cases = {
    "no linking section": { linking: [] },
    "no reloc.CODE section": { relocCode: [] },
    "no reloc.DATA section": { relocData: [] },
    "does not target its section": { relocCode: custom("reloc.CODE", [5, 0]) },
    "call without a relocation|reloc.CODE": { relocCode: custom("reloc.CODE", [4, 1, 4, 5, 2, 0]) },
    "read past the end": { relocData: custom("reloc.DATA", [5, 9]) },
    "unsupported relocation type": { relocData: custom("reloc.DATA", [5, 1, 9, 5, 3, 0]) },
    "is stale": { relocData: custom("reloc.DATA", [5, 1, 5, 20, 3, 0]) },
    "wrong symbol|refers to symbol kind": { relocData: custom("reloc.DATA", [5, 1, 5, 20, 0, 0]) },
    "unsupported linking version": { linking: custom("linking", [1]) },
    "no symbol table": { linking: custom("linking", [2]) },
    "duplicate section": { name: custom("linking", [2]) },
  };
  for (const [message, tamper] of Object.entries(cases)) {
    assert.throws(() => stripPanicData(link(program({ tamper })), identity), new RegExp("strip-panic-relocs: .*(" + message + ")"), message);
  }
  const good = link(program());
  assert.throws(() => analyze(good.subarray(0, good.length - 3)), /strip-panic-relocs/);
  assert.throws(() => analyze(Buffer.from("not wasm")), /not a core module/);
});

test("an empty reloc.CODE does not turn live addresses into dead ones", () => {
  assert.throws(() => analyze(link(program({ tamper: { relocCode: custom("reloc.CODE", [4, 0]) } }))), /call without a relocation/);
});

test("(d) the output is deterministic", () => {
  const run = () => stripPanicData(link(program()), dropOperands);
  assert.deepEqual(run(), run());
});

test("(e) a tail-merged string with a live user is kept whole", () => {
  const symbols = [...SYMBOLS, ["tail", 4, 4]];
  assert.deepEqual(ranges({ ...user([addr("tail"), LOAD8, 0, 0]), symbols }), [[BASE + 8, BASE + 24]]);
  // The same symbol shared by a panic and a live caller.
  assert.deepEqual(ranges(user([addr("loc"), call(PANIC), addr("loc"), LOAD8, 0, 0])), []);
});

test("an address is dead only when nothing but an unread parameter can receive it", () => {
  const other = { name: "other", type: 1, code: [GET, 0, LOAD8, 0, 0, DROP] };
  const forward = { name: "forward", type: 1, code: [GET, 0, call(PANIC), UNREACHABLE] };
  const leaky = { name: "leaky", type: 1, code: [GET, 0, LOAD8, 0, 0, DROP, GET, 0, call(PANIC), UNREACHABLE] };
  const withFuncs = (code, locals) => ranges({ funcs: [other, forward, leaky, { name: "user", type: 0, exported: "user", code, locals }] });
  const dead = {
    "position independent address": [CONST, 0, addr("loc", 11), ADD, call(PANIC), UNREACHABLE],
    "through a local": [addr("loc"), SET, 0, GET, 0, call(PANIC), UNREACHABLE],
    "through a forwarding wrapper": [addr("loc"), call("forward")],
  };
  for (const [name, code] of Object.entries(dead)) assert.deepEqual(withFuncs(code, 1), DEAD, name);
  const live = {
    "passed to another function": [addr("loc"), call("other")],
    "loaded by the wrapper": [addr("loc"), call("leaky")],
    "local.tee": [addr("loc"), TEE, 0, call(PANIC), UNREACHABLE],
    "local with a second read": [addr("loc"), SET, 0, GET, 0, LOAD8, 0, 0, DROP, GET, 0, call(PANIC), UNREACHABLE],
    "loaded before the call": [addr("loc"), LOAD8, 0, 0, call(PANIC), UNREACHABLE],
  };
  for (const [name, code] of Object.entries(live)) assert.deepEqual(withFuncs(code, 1), [], name);
});

test("only diverging core and alloc helpers are stubbed", () => {
  const p = program(), swap = (h) => link({ ...p, funcs: [h, ...p.funcs.slice(1)] });
  for (const code of [[GET, 0, DROP], [GET, 0, 0x04, 0x40, 0x0f, END, UNREACHABLE], [GET, 0, 0x0d, 0, UNREACHABLE], [0x02, 0x40, 0x0c, 1, END, UNREACHABLE]]) {
    assert.throws(() => analyze(swap({ ...helper, code })), /panic helper core::panicking::panic can return/);
  }
  for (const path of ["sentropic_bash_kernel::panicking::panic", "sentropic_bash_kernel::core::panicking::panic", "core::option::Option<T>::expect", "core::option::expect_failed_not", "sentropic_bash_kernel::fiber::Fiber::end_fail", "<core::panicking::X as a::B>::c"]) {
    assert.ok(!HELPER_RE.test(path), path);
  }
  for (const path of ["core::panicking::panic_bounds_check", "core::option::expect_failed", "alloc::raw_vec::handle_error"]) assert.ok(HELPER_RE.test(demangle(legacy(path))), path);
});

test("an address that survives in the final module is kept with its targets", () => {
  // identity leaves the dead operand in place, so the audit must keep the Location and its path.
  const { wasm, stats } = stripPanicData(link(program()), identity);
  assert.deepEqual(stats.keptByAudit, [BASE + 8]);
  assert.equal(stats.bytes.zeroed, 0);
  assert.equal(analyzeData(wasm).toString("latin1", 0, 8), "src/a.rs");
});

test("the audit also reads the data words", () => {
  // The pointer at 28 has a value but no relocation: only the audit can see it.
  const p = program(), raw = bytes();
  raw.writeUInt32LE(BASE + 8, 28);
  const { stats } = stripPanicData(link({ ...p, bytes: raw, relocs: [[8, "path"]] }), dropOperands);
  assert.deepEqual([stats.keptByAudit, stats.bytes.zeroed], [[BASE + 8], 0]);
});

test("B2: the audit reads unaligned data words", () => {
  // A live symbol holds, at offset 2 and without a relocation, a pointer to the dead Location.
  const raw = Buffer.concat([bytes(), Buffer.alloc(8)]), symbols = [...SYMBOLS, ["holder", 32, 8]];
  raw.writeUInt32LE(BASE + 8, 34);
  const p = { ...program(user([addr("holder"), LOAD8, 0, 0])), bytes: raw, symbols };
  assert.deepEqual(analyze(link(p)).ranges, DEAD);
  for (const optimize of [dropOperands, pinnedBinaryen]) {
    const { stats } = stripPanicData(link(p), optimize);
    assert.deepEqual([stats.keptByAudit, stats.bytes.zeroed], [[BASE + 8], 0]);
  }
});

test("B2: the audit reads a data word whose zero bytes were trimmed from the segment", () => {
  const raw = bytes(), symbols = [...SYMBOLS.slice(0, 3), ["table", 28, 2]];
  raw.writeUInt32LE(BASE + 8, 28);
  const wasm = link({ ...program({ symbols, relocs: [[8, "path"]] }), bytes: raw.subarray(0, 30) });
  assert.deepEqual(survivingAddresses(wasm, [[BASE + 8, BASE + 24]]), [BASE + 8]);
  // Leading bytes: 0x00040000 at BASE - 2 shows only its last two bytes, 04 00, in the segment.
  const lead = link({ ...program({ symbols: [], relocs: [], funcs: [] }), funcs: [], bytes: Buffer.from([4, 0]) });
  assert.deepEqual(survivingAddresses(lead, [[0x40000, 0x40010]]), [0x40000]);
});

test("B1: a folded bound of a live table is not a use of the dead symbol next to it", () => {
  // The shapes behind the kernel hits 1202092 (end of a table, negative index) and 1217360 (start - 8, then a
  // pre-increment). The rules are right that the Location is dead; the audit keeps it because of the literal.
  const at = (sym, offset) => ({ funcs: [{ name: "user", type: 5, exported: "user", code: [addr(sym), GET, 0, ADD, CONST, ...pad5(offset), ADD, LOAD8, 0, 0] }] });
  for (const [sym, offset, hit, index, char] of [["path", 8, BASE + 8, -8, "s"], ["keep", -8, BASE + 16, 8, "k"]]) {
    const wasm = link(program(at(sym, offset)));
    assert.ok(analyze(wasm).ranges.some(([a, b]) => hit >= a && hit < b), sym);
    const out = stripPanicData(wasm, pinnedBinaryen);
    assert.deepEqual(out.stats.keptByAudit, [hit]);
    assert.equal(new WebAssembly.Instance(new WebAssembly.Module(out.wasm)).exports.user(index), char.charCodeAt(0));
  }
});

test("B1: an address computed from a mutable global is refused", () => {
  // 500 + 536 is inside the dead Location, and neither number is a data address.
  const p = program(user([GLOBAL, 0, CONST, ...pad5(536), ADD, LOAD8, 0, 0]));
  for (const name of [undefined, "counter"]) {
    assert.throws(() => stripPanicData(link({ ...p, globals: [{ name, mut: true, init: 500 }] }), pinnedBinaryen), /unsupported mutable global 0/);
  }
  assert.deepEqual(analyze(link({ ...program(), globals: [{ name: "__stack_pointer", mut: true, init: 512 }] })).ranges, DEAD);
});

test("B1, outside the contract: an address computed from an integer in memory is not seen", () => {
  // Pins the documented limit, not a wanted result. If this fails because the bytes are kept, update the contract.
  const raw = bytes();
  raw.writeUInt32LE(500, 28);
  const p = { ...program({ ...user([addr("table"), 0x28, 0, 0, CONST, ...pad5(536), ADD, LOAD8, 0, 0]), relocs: [[8, "path"]] }), bytes: raw };
  const { wasm, stats } = stripPanicData(link(p), pinnedBinaryen);
  assert.deepEqual([stats.keptByAudit, stats.bytes.zeroed], [[], 24]);
  assert.equal(new WebAssembly.Instance(new WebAssembly.Module(wasm)).exports.user(), 0); // 8 before the step
});

test("position independent relocations: address (11), GOT entry (7), table index (12)", () => {
  assert.deepEqual(ranges(user([CONST, 0, addr("loc", 11), ADD, LOAD8, 0, 0])), []);
  assert.throws(() => ranges(user([CONST, { type: 11, sym: "loc", value: BASE + 9 }, LOAD8, 0, 0])), /is stale/);
  // The relocation keeps the symbol whatever the initializer says, and the initializer is a root by itself.
  const got = (init, code) => analyze(link({ ...program(user(code)), globals: [{ init }] })).ranges;
  assert.deepEqual(got(0, [GLOBAL, { type: 7, sym: "loc", value: 0 }, LOAD8, 0, 0]), []);
  assert.deepEqual(got(BASE + 8, [CONST, 0]), []);
  assert.deepEqual(got(0, [CONST, 0]), DEAD);
  // A function that only the table reaches keeps its data.
  const indirect = { name: "indirect", type: 3, code: [addr("loc"), LOAD8, 0, 0] };
  const pointer = { name: "user", type: 3, exported: "user", code: [CONST, { type: 12, sym: "indirect", value: 1 }] };
  const table = (elements) => analyze(link({ ...program({ funcs: [indirect, pointer] }), elements })).ranges;
  assert.deepEqual(table(["indirect"]), []);
  assert.deepEqual(table(["read_keep"]), DEAD);
});

test("a layout symbol used as a data address fails closed", () => {
  const at = (offset) => ranges({ ...user([addr("__data_end"), LOAD8, 0, 0]), symbols: [...SYMBOLS, ["__data_end", offset, 0]] });
  assert.throws(() => at(8), /layout symbol __data_end is used as a data address/);
  assert.deepEqual(at(32), DEAD);
});

test("linker sections never reach the output", () => {
  const out = stubHelpers(analyze(link(program({ tamper: { extra: custom("component-type:x", [1]) } })))).toString("latin1");
  for (const name of ["linking", "reloc.", "name"]) assert.ok(!out.includes(name), name);
  assert.ok(out.includes("component-type:x"));
  assert.throws(() => stripPanicData(link(program()), (w) => Buffer.concat([w, Buffer.from(custom("name", []))])), /section name survived/);
});

test("with the pinned Binaryen the zeroed module still runs", () => {
  const { wasm, stats } = stripPanicData(link(program()), pinnedBinaryen);
  assert.equal(stats.bytes.zeroed, 24);
  assert.deepEqual(survivingAddresses(wasm, DEAD), []);
  const { exports } = new WebAssembly.Instance(new WebAssembly.Module(wasm));
  assert.equal(exports.keep(), "k".charCodeAt(0));
  assert.throws(() => exports.panics(), WebAssembly.RuntimeError);
  assert.deepEqual([...new Uint8Array(exports.memory.buffer, BASE, 24)], Array(24).fill(0));
});

test("the kernel panic handler still ignores its PanicInfo", () => {
  // The whole step rests on this: a handler that reads the message would make panic data observable.
  const source = readFileSync(join(repoRoot, "kernel", "src", "lib.rs"), "utf8");
  assert.match(source, /#\[panic_handler\]\nfn panic\(_info: &core::panic::PanicInfo\) -> ! \{\n    core::arch::wasm32::unreachable\(\)\n\}/);
});

// Stand-ins for Binaryen: the real one drops the operand of the stubbed call; this one drops the constant.
function dropOperands(wasm) {
  const out = Buffer.from(wasm), needle = Buffer.from([CONST, ...pad5(BASE + 8)]);
  for (let i; (i = out.indexOf(needle)) >= 0;) out.set([CONST, ...pad5(0)], i);
  return out;
}
function pinnedBinaryen(wasm) {
  const dir = scratch("strip-panic"), input = join(dir, "in.wasm"), output = join(dir, "out.wasm");
  writeFileSync(input, wasm);
  execFileSync(toolBin("binaryen"), ["--mvp-features", "--enable-mutable-globals", ...ABORT_PASSES, "-Oz", input, "-o", output]);
  return readFileSync(output);
}
/** The bytes of the only data segment. */
function analyzeData(wasm) { return wasm.subarray(wasm.length - 32); }
