import assert from "node:assert/strict";
import test from "node:test";
import { decodeWasm } from "../../tools/lazy/decode.mjs";
import { computeClosures, formatGroups } from "../../tools/lazy/graph.mjs";
import { loadGroups, validateGroups } from "../../tools/lazy/groups.mjs";

const header = [0, 97, 115, 109, 1, 0, 0, 0];
const emptyType = [0x60, 0, 0];
const i32Param = [0x60, 1, 0x7f, 0];
const i32Result = [0x60, 0, 1, 0x7f];
const table = [0x70, 0, 1];
const end = 0x0b;

function u32(value) {
  const bytes = [];
  do {
    const payload = value % 128;
    value = Math.floor(value / 128);
    bytes.push(payload + (value ? 128 : 0));
  } while (value);
  return bytes;
}

const vector = (entries) => [...u32(entries.length), ...entries.flat()];
const section = (id, payload) => [id, ...vector(payload)];
const name = (value) => vector([...Buffer.from(value)]);
const exported = (label, kind, index) => [...name(label), kind, ...u32(index)];
const imported = (label, kind, descriptor) => [...name("env"), ...name(label), kind, ...descriptor];
const call = (target) => [0x10, ...u32(target)];
const tail = (target) => [0x12, ...u32(target)];
const ref = (target) => [0xd2, ...u32(target)];
const body = (...instructions) => [0, ...instructions.flat(), end];

function wasm({
  types = [emptyType], imports = [], signatures, tables = [], globals = [],
  exports = [], start, elements = [], bodies = [],
} = {}) {
  const declarations = signatures ?? bodies.map(() => 0);
  return Uint8Array.from([
    ...header,
    ...section(1, vector(types)),
    ...(imports.length ? section(2, vector(imports)) : []),
    ...section(3, vector(declarations.map(u32))),
    ...(tables.length ? section(4, vector(tables)) : []),
    ...(globals.length ? section(6, vector(globals)) : []),
    ...(exports.length ? section(7, vector(exports)) : []),
    ...(start === undefined ? [] : section(8, u32(start))),
    ...(elements.length ? section(9, vector(elements)) : []),
    ...section(10, vector(bodies.map(vector))),
  ]);
}

const jq = "sentropic_bash_kernel::cmd::cmd_jq::";
const yq = "sentropic_bash_kernel::cmd::cmd_yq::";
const jqLaunch = { command: "jq", index: 0 };
const yqLaunch = { command: "yq", index: 2 };

test("direct calls and return_call keep exclusive dependencies with a verified launch", () => {
  const bytes = wasm({ bodies: [body(call(1)), body(tail(2)), body()] });
  assert.deepEqual(decodeWasm(bytes).functions.map(({ edges }) => edges.map(({ opcode, target }) => [opcode, target])), [
    [[0x10, 1]], [[0x12, 2]], [],
  ]);
  const names = { 0: jq + "cli::start", 1: jq + "jq_core::eval" };
  const result = computeClosures(bytes, { names, verifiedLaunches: [jqLaunch] });
  assert.deepEqual(result.groups[0].labels, ["f0", "f1", "f2"]);
  assert.deepEqual(result.guarded, [{ family: "m-jq", index: 0 }]);
  const unverified = computeClosures(bytes, { names });
  assert.deepEqual(unverified.guarded, []);
  assert.deepEqual(unverified.eager, [0, 1, 2]);
  assert.deepEqual(unverified.hoists.map(({ reason }) => reason.kind), ["no guarded reachability", "no guarded reachability"]);
});

test("indirect and tail-indirect calls root targets by structural signature, including imports", () => {
  const bytes = wasm({
    types: [emptyType, i32Param, i32Param, i32Result],
    imports: [imported("callback", 0, [1]), imported("table", 1, table),
      imported("memory", 2, [0, 1]), imported("global", 3, [0x7f, 0])],
    signatures: [0, 0, 2, 3],
    bodies: [
      body([0x41, 0, 0x41, 0, 0x11, 1, 0], call(4), [0x1a]),
      body([0x41, 0, 0x41, 0, 0x13, 2, 0]),
      body(),
      body([0x41, 1]),
    ],
  });
  assert.ok(WebAssembly.validate(bytes));
  const decoded = decodeWasm(bytes);
  assert.deepEqual(decoded.imports.map(({ kind, index }) => [kind, index]), [[0, 0], [1, 0], [2, 0], [3, 0]]);
  assert.deepEqual([decoded.functions[1].edges[0], decoded.functions[2].edges[0]]
    .map(({ opcode, typeIndex, tableIndex }) => [opcode, typeIndex, tableIndex]), [[0x11, 1, 0], [0x13, 2, 0]]);
  const result = computeClosures(bytes, {
    names: { 1: jq + "cli::start", 3: jq + "callback", 4: jq + "different_result" },
    verifiedLaunches: [{ command: "jq", index: 1 }],
  });
  assert.deepEqual(result.eager, [0, 2, 3]);
  assert.deepEqual(result.groups[0].labels, ["f0", "f3"]);
  assert.deepEqual(result.hoists.map(({ index, reason }) => [index, reason.kind]), [[3, "unknown indirect target"]]);
  assert.throws(() => computeClosures(bytes, { verifiedLaunches: [jqLaunch] }), /invalid verified launch/);
});

test("unknown indirect targets remain eager even when guarded code calls them directly", () => {
  const bytes = wasm({
    types: [emptyType, i32Param, i32Param], tables: [table], signatures: [0, 2, 0],
    bodies: [body([0x41, 0], call(1)), body(), body([0x41, 0, 0x41, 0, 0x11, 1, 0])],
  });
  const result = computeClosures(bytes, { verifiedLaunches: [jqLaunch] });
  assert.deepEqual(result.groups[0].labels, ["f0"]);
  assert.deepEqual(result.eager, [1, 2]);
  assert.equal(result.hoists[0].reason.kind, "unknown indirect target");
  assert.equal(result.hoists[0].reason.source, 2);
});

test("exports, start, ref.func, all element modes, and global/table initializers root function indices", () => {
  const bytes = wasm({
    tables: [table, [0x40, 0, ...table, ...ref(6), end]],
    globals: [[0x70, 0, ...ref(5), end]],
    exports: [exported("run", 0, 0), exported("table", 1, 0), exported("global", 3, 0)],
    start: 1,
    elements: [
      [0, 0x41, 0, end, ...vector([2])],
      [1, 0, ...vector([3])],
      [7, 0x70, ...vector([[...ref(4), end]])],
      [6, 0, 0x41, 0, end, 0x70, ...vector([[0xd0, 0x70, end]])],
    ],
    bodies: [body(), body(), body(), body(), body(), body(), body(), body(), body(ref(7), [0x1a])],
  });
  const decoded = decodeWasm(bytes);
  assert.deepEqual(decoded.exports.map(({ kind, index }) => [kind, index]), [[0, 0], [1, 0], [3, 0]]);
  assert.equal(decoded.start, 1);
  assert.deepEqual(decoded.elements.map(({ tableIndex, refs }) => [tableIndex, refs.map(({ target }) => target)]), [
    [0, [2]], [undefined, [3]], [undefined, [4]], [0, []],
  ]);
  assert.equal(decoded.globals[0].refs[0].target, 5);
  assert.equal(decoded.tables[1].refs[0].target, 6);
  assert.equal(decoded.functions[8].edges[0].target, 7);
  const names = Object.fromEntries(decoded.functions.map((_, index) => [index, jq + index]));
  const result = computeClosures(bytes, {
    names, verifiedLaunches: [jqLaunch, { command: "jq", index: 8 }],
  });
  assert.deepEqual(result.eager, [0, 1, 2, 3, 4, 5, 6, 7]);
  assert.deepEqual(result.guarded, [{ family: "m-jq", index: 8 }]);
  assert.deepEqual(result.hoists.map(({ reason }) => reason.kind), [
    "export", "start", "element", "element", "element", "global initializer", "table initializer", "ref.func",
  ]);
});

test("eager ls hoists a merged sed-style helper and its dependencies to a fixed point", () => {
  const bytes = wasm({
    exports: [exported("ls", 0, 3)],
    bodies: [body(call(1)), body(call(2)), body(), body(call(1))],
  });
  const names = {
    0: jq + "cli::start", 1: "sentropic_bash_kernel::cmd::sed_core::charge_copy",
    2: jq + "dependency", 3: "sentropic_bash_kernel::cmd::cmd_ls::start",
  };
  const result = computeClosures(bytes, { names, verifiedLaunches: [jqLaunch] });
  assert.deepEqual(result.eager, [1, 2, 3]);
  assert.deepEqual(result.groups[0].labels, ["f0"]);
  assert.deepEqual(result.hoists.map(({ label, reason }) => [label, reason.kind, reason.source]), [
    ["f1", "eager dependency", 3], ["f2", "eager dependency", 1],
  ]);
  assert.equal(result.groups[0].beforeBytes - result.groups[0].afterBytes,
    result.hoists.reduce((sum, { bodySize }) => sum + bodySize, 0));
});

test("shared inflate stays eager even on a guarded path", () => {
  const bytes = wasm({ bodies: [body(call(1)), body(call(2)), body()] });
  const result = computeClosures(bytes, {
    names: { 1: "sentropic_bash_kernel::inflate::decode", 2: jq + "child" },
    verifiedLaunches: [jqLaunch],
  });
  assert.deepEqual(result.eager, [1, 2]);
  assert.deepEqual(result.groups[0].labels, ["f0"]);
});

test("m-yq can call m-jq and keeps the yq adapter distinct from jq_core", () => {
  const bytes = wasm({ bodies: [body(call(1)), body(), body(call(3)), body(call(1))] });
  const result = computeClosures(bytes, {
    names: { 1: jq + "jq_core::evaluate", 3: "sentropic_bash_kernel::cmd::parts::y_run::step" },
    verifiedLaunches: [jqLaunch, yqLaunch],
  });
  assert.deepEqual(result.rejectedEdges, []);
  assert.deepEqual(result.eager, []);
  assert.deepEqual(result.groups.map(({ labels }) => labels), [["f0", "f1"], ["f2", "f3"]]);
});

test("undeclared reverse dependency reports every edge with an exact launch witness", () => {
  const bytes = wasm({ bodies: [body(call(1)), body(call(3), call(3)), body(call(3)), body(call(4)), body()] });
  const sourceEdges = decodeWasm(bytes).functions[1].edges;
  const jqEdge = decodeWasm(bytes).functions[0].edges[0];
  const result = computeClosures(bytes, {
    names: { 1: jq + "jq_core::evaluate", 3: yq + "adapter", 4: yq + "helper" },
    verifiedLaunches: [jqLaunch, yqLaunch],
  });
  assert.deepEqual(result.rejectedEdges, sourceEdges.map(({ offset }) => ({
    source: 1, target: 3, fromFamily: "m-jq", toFamily: "m-yq", offset,
    path: { indices: [0, 1, 3], labels: ["f0", "f1", "f3"], offsets: [jqEdge.offset, offset] },
  })));
  assert.deepEqual(result.groups.map(({ labels }) => labels), [["f0", "f1"], ["f2"]]);
  assert.deepEqual(result.hoists.map(({ label, reason }) => [label, reason.kind]), [
    ["f3", "undeclared family dependency"], ["f4", "eager dependency"],
  ]);
});

test("transitive dependsOn masks allow a direct call across more than one dependency", () => {
  const config = structuredClone(loadGroups());
  config.groups.push({ name: "m-extra", commands: ["extra"], symbolPrefixes: ["extra::"], dependsOn: ["m-yq"] });
  const bytes = wasm({ bodies: [body(), body(), body(), body(call(0))] });
  const result = computeClosures(bytes, {
    config, verifiedLaunches: [jqLaunch, yqLaunch, { command: "extra", index: 3 }],
  });
  assert.deepEqual(result.rejectedEdges, []);
  assert.deepEqual(result.groups.map(({ labels }) => labels), [["f0"], ["f2"], ["f3"]]);
});

test("recursive SCCs stay together and eager entry hoists the complete cycle", () => {
  const bodies = [body(call(1)), body(tail(0)), body()];
  const options = { names: { 1: jq + "recur" }, verifiedLaunches: [jqLaunch, yqLaunch] };
  const lazy = computeClosures(wasm({ bodies }), options);
  assert.deepEqual(lazy.recursive, [[0, 1]]);
  assert.deepEqual(lazy.groups[0].labels, ["f0", "f1"]);
  const eager = computeClosures(wasm({ bodies, exports: [exported("recur", 0, 1)] }), options);
  assert.deepEqual(eager.recursive, [[0, 1]]);
  assert.deepEqual(eager.eager, [0, 1]);
  assert.deepEqual(eager.guarded, [{ family: "m-yq", index: 2 }]);
});

test("a recursive SCC spanning families is hoisted as one unit", () => {
  const bytes = wasm({ bodies: [body(call(2)), body(), body(tail(0))] });
  const result = computeClosures(bytes, { verifiedLaunches: [jqLaunch, yqLaunch] });
  assert.deepEqual(result.recursive, [[0, 2]]);
  assert.deepEqual(result.eager, [0, 1, 2]);
  assert.deepEqual(result.guarded, []);
  assert.deepEqual(result.rejectedEdges[0].path.labels, ["f0", "f2"]);
});

test("strict decoder rejects unsupported opcodes and malformed immediates everywhere", () => {
  const cases = [
    [body([0x00, 0xff]), /unsupported opcode 0xff/],
    [body([0xfc, 0x12]), /unsupported opcode 0xfc:18/],
    [body([0xfd, 0x0c]), /unsupported opcode 0xfd/],
    [body([0x10, 0x80, 0x80, 0x80, 0x80, 0x10]), /invalid wasm u32/],
    [[0, 0x12, 0x80], /truncated wasm field/],
    [body([0x41, 0x80, 0x80, 0x80, 0x80, 0x08]), /invalid wasm s32/],
    [body([0x44, 0, 0, 0]), /truncated wasm field/],
    [body([0x02, 0x7b]), /invalid block type/],
    [body([0x0c, 1]), /invalid label index/],
    [body([0x13, 0, 0]), /invalid table index/],
    [body(ref(6)), /invalid function index/],
    [body([0x05]), /unexpected else/],
    [[0, end, end], /trailing wasm bytes/],
  ];
  for (const [invalid, message] of cases) {
    assert.throws(() => computeClosures(wasm({ bodies: [invalid] })), message);
  }
  assert.throws(() => decodeWasm(wasm({ globals: [[0x70, 0, 0xff, end]] })), /unsupported constant opcode/);
  assert.throws(() => decodeWasm(wasm({ tables: [table], elements: [[8]] })), /unsupported element flags/);
  assert.throws(() => decodeWasm(wasm({ imports: [imported("tag", 4, [0, 0])] })), /unsupported import kind/);
});

test("group configuration is immutable, ordered and rejects ambiguous rules and dependencies", () => {
  const config = loadGroups();
  assert.deepEqual(config.groups.map(({ name }) => name), ["m-jq", "m-yq"]);
  assert.deepEqual(config.groups[1].dependsOn, ["m-jq"]);
  assert.throws(() => config.groups[0].commands.push("other"), TypeError);
  const copy = structuredClone(config);
  const snapshot = validateGroups(copy);
  copy.groups[0].symbolPrefixes[0] = "changed::";
  assert.deepEqual(snapshot, config);

  const cases = [
    [(draft) => { draft.groups[0].dependsOn = ["m-yq"]; }, /dependsOn cycle: m-jq -> m-yq -> m-jq/],
    [(draft) => { draft.groups[0].dependsOn = ["m-missing"]; }, /unknown dependsOn family/],
    [(draft) => { draft.groups[0].dependsOn = ["m-jq", "m-jq"]; }, /duplicate m-jq dependsOn/],
    [(draft) => { draft.groups[1].name = "m-jq"; }, /duplicate family name/],
    [(draft) => { draft.groups[1].commands = ["jq"]; }, /overlapping command/],
    [(draft) => { draft.groups[1].symbolPrefixes = [jq + "jq_core::"]; }, /overlapping symbol prefixes/],
    [(draft) => { draft.eagerPrefixes = [yq]; }, /overlapping symbol prefixes/],
    [(draft) => { delete draft.groups[0].dependsOn; }, /invalid group fields/],
  ];
  for (const [edit, message] of cases) {
    const draft = structuredClone(config);
    edit(draft);
    assert.throws(() => validateGroups(draft), message);
  }
});

test("groups.txt emits the complete configured order and short labels with one trailing LF", () => {
  const jqGroup = { name: "m-jq", labels: ["f10", "f2", "f0"] };
  const yqGroup = { name: "m-yq", labels: ["f3"] };
  const expected = "m-jq\nf0\nf2\nf10\n\nm-yq\nf3\n";
  assert.equal(formatGroups([yqGroup, jqGroup]), expected);
  assert.equal(formatGroups([jqGroup, yqGroup]), expected);
  assert.throws(() => formatGroups([jqGroup]), /missing group m-yq/);
  assert.throws(() => formatGroups([jqGroup, { ...yqGroup, labels: [] }]), /empty group/);
  assert.throws(() => formatGroups([jqGroup, jqGroup]), /duplicate group/);
  assert.throws(() => formatGroups([jqGroup, { ...yqGroup, labels: ["f2"] }]), /duplicate label/);
  assert.throws(() => formatGroups([jqGroup, { ...yqGroup, labels: ["$f3"] }]), /invalid short label/);
  assert.throws(() => formatGroups([jqGroup, { ...yqGroup, name: "" }]), /unexpected group/);
});
