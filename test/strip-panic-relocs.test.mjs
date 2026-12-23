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

const CONST = 0x41, CALL = 0x10, GET = 0x20, SET = 0x21, TEE = 0x22, END = 0x0b, UNREACHABLE = 0x00, DROP = 0x1a, LOAD8 = 0x2d, ADD = 0x6a;
const addr = (sym, type = 4) => [CONST, { type, sym }];
const call = (sym) => [CALL, { type: 0, sym }];
const PANIC = legacy("core::panicking::panic");
const TYPES = [[0, 0], [1, 0], [2, 0], [0, 1], [2, 1]]; // [params, results], all i32

/** funcs: { name, type, code, locals, exported }; symbols: [name, offset, size]; relocs: [offset, symbol]. */
function link({ funcs, bytes, symbols, relocs = [], tamper = {} }) {
  const data = Buffer.from(bytes), dataAt = new Map(symbols.map(([n, o]) => [n, BASE + o]));
  const all = [...funcs.map((f) => f.name), ...symbols.map(([n]) => n)];
  const codeRelocs = [], code = [...leb(funcs.length)];
  for (const f of funcs) {
    const body = f.locals ? [1, ...leb(f.locals), 0x7f] : [0], marks = [];
    for (const x of [...f.code.flat(Infinity), END]) {
      if (typeof x === "number") { body.push(x); continue; }
      marks.push([body.length, x]);
      body.push(...pad5(x.type === 0 ? funcs.findIndex((g) => g.name === x.sym) : dataAt.get(x.sym)));
    }
    const size = leb(body.length);
    for (const [at, x] of marks) codeRelocs.push([x.type, ...leb(code.length + size.length + at), ...leb(all.indexOf(x.sym)), ...(x.type === 0 ? [] : [0])]);
    code.push(...size, ...body);
  }
  const head = [...leb(1), 0x00, CONST, 0x80, 0x08, END, ...leb(data.length)];
  const dataRelocs = relocs.map(([off, sym]) => { data.writeUInt32LE(dataAt.get(sym), off); return [5, ...leb(head.length + off), ...leb(all.indexOf(sym)), 0]; });
  const table = vec([
    ...funcs.map((f, i) => [0, 0, ...leb(i), ...str(f.name)]),
    ...symbols.map(([n, o, size]) => [1, 0, ...str(n), 0, ...leb(o), ...leb(size)]),
  ]);
  const parts = {
    type: section(1, vec(TYPES.map(([p, r]) => [0x60, ...vec(Array(p).fill([0x7f])), ...vec(Array(r).fill([0x7f]))]))),
    function: section(3, vec(funcs.map((f) => [f.type]))),
    memory: section(5, [1, 0, 1]),
    export: section(7, vec([[...str("memory"), 2, 0], ...funcs.flatMap((f, i) => (f.exported ? [[...str(f.exported), 0, i]] : []))])),
    code: section(10, code),
    data: section(11, [...head, ...data]),
    linking: custom("linking", [2, 8, ...leb(table.length), ...table]),
    relocCode: custom("reloc.CODE", [4, ...vec(codeRelocs)]),
    relocData: custom("reloc.DATA", [5, ...vec(dataRelocs)]),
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

test("linker sections never reach the output", () => {
  const out = stubHelpers(analyze(link(program({ tamper: { extra: custom("component-type:x", [1]) } })))).toString("latin1");
  for (const name of ["linking", "reloc.", "name"]) assert.ok(!out.includes(name), name);
  assert.ok(out.includes("component-type:x"));
  assert.throws(() => stripPanicData(link(program()), (w) => Buffer.concat([w, Buffer.from(custom("name", []))])), /section name survived/);
});

test("with the pinned Binaryen the zeroed module still runs", () => {
  const dir = scratch("strip-panic"), input = join(dir, "in.wasm"), output = join(dir, "out.wasm");
  const { wasm, stats } = stripPanicData(link(program()), (w) => {
    writeFileSync(input, w);
    execFileSync(toolBin("binaryen"), ["--mvp-features", ...ABORT_PASSES, "-Oz", input, "-o", output]);
    return readFileSync(output);
  });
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
/** The bytes of the only data segment. */
function analyzeData(wasm) { return wasm.subarray(wasm.length - 32); }
