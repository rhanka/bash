import assert from "node:assert/strict";
import { test } from "node:test";
import { createAssetResolver } from "../../host/lazy/assets.js";
import { validateEntry } from "../../host/lazy/verify.js";
import { sha256 } from "../../tools/lib.mjs";
import { auditSplit } from "../../tools/lazy/audit.mjs";
import { createSplitManifest } from "../../tools/lazy/manifest.mjs";

const str = (value) => [Buffer.byteLength(value), ...Buffer.from(value)];
const vector = (items) => [items.length, ...items.flat()];
const section = (id, payload) => [id, payload.length, ...payload];
const wasm = (...sections) => Uint8Array.from([0, 97, 115, 109, 1, 0, 0, 0, ...sections.flat()]);
const types = section(1, vector([[0x60, 0, 0], [0x60, 0, 1, 0x7f]]));
const functions = (...types) => section(3, vector(types));
const code = (...ops) => section(10, vector(ops.map((body) => [body.length + 2, 0, ...body, 0x0b])));
const exported = (name, kind) => [...str(name), kind, 0];
const imported = (module, name, kind, descriptor) => [...str(module), ...str(name), kind, ...descriptor];
const segment = (slot, ...targets) => [0, 0x41, slot, 0x0b, ...vector(targets)];
const table = section(4, vector([[0x70, 0, 4]]));
const memory = section(5, vector([[0, 1]]));
const global = section(6, vector([[0x7f, 1, 0x41, 0, 0x0b]]));
const element = (...segments) => section(9, vector(segments));
const nameEntries = vector(["f0", "f1", "f2"].map((symbol, index) => [index, ...str(symbol)]));
const names = section(0, [...str("name"), 1, nameEntries.length, ...nameEntries]);

function fixture({
  primaryElems = [], primaryCode = [0x41, 1, 0x11, 0, 0],
  sideModule = "primary", sideTableName = "dispatch", sideTableSize = 4,
  sideMemory = [], sideStart = [], sideData = [], sideResources = [],
  jqSegments = [segment(1, 0)], yqSegments = [segment(2, 0)],
  jqCode = [], jqType = 0, jqSymbols = "0:f1\n", placeholders = "table 0\n1:f1\n2:f2\n",
} = {}) {
  const primary = {
    bytes: wasm(types, functions(0), table, memory, global,
      section(7, vector([exported("dispatch", 1), exported("memory", 2), exported("sp", 3)])),
      element(...primaryElems), code(primaryCode)),
    symbols: "0:f0\n",
  };
  const side = (segments, type, ops, jq) => wasm(types,
    section(2, vector([
      imported(jq ? sideModule : "primary", jq ? sideTableName : "dispatch", 1, [0x70, 0, jq ? sideTableSize : 4]),
      ...(jq ? sideResources : []),
    ])),
    functions(type), jq ? sideMemory : [], jq ? sideStart : [], element(...segments), code(ops), jq ? sideData : []);
  return {
    namedWasm: wasm(types, functions(0, 0, 0), table, memory, global, code([], [], []), names),
    groups: [{ name: "m-jq", labels: ["f1"] }, { name: "m-yq", labels: ["f2"] }],
    primary,
    secondaries: [
      { name: "m-jq", bytes: side(jqSegments, jqType, jqCode, true), symbols: jqSymbols },
      { name: "m-yq", bytes: side(yqSegments, 0, [], false), symbols: "0:f2\n" },
    ],
    placeholders,
    allowedImports: {
      "m-jq": [{ name: "dispatch", kind: "table" }, { name: "sp", kind: "global" }, { name: "memory", kind: "memory" }],
      "m-yq": [{ name: "dispatch", kind: "table" }],
    },
  };
}

test("audits v132 maps and validates immutable manifest entries against the host contract", async () => {
  const input = fixture({
    primaryElems: [segment(0, 0), [4, 0x41, 1, 0x0b, 2, 0xd0, 0x70, 0x0b, 0xd0, 0x70, 0x0b]],
    sideResources: [imported("primary", "sp", 3, [0x7f, 1]), imported("primary", "memory", 2, [0, 1])],
    yqSegments: [segment(2, 0, 0)],
    placeholders: "table 0\n1:f1\n2:f2\n3:f2\n",
  });
  const audit = auditSplit(input);
  const urls = Object.fromEntries(audit.map(({ name }) => [name, `https://assets.example/${name}.wasm`]));
  const metadata = { urls, abiRevision: 7 };
  const manifest = createSplitManifest(audit, metadata);
  const { buildId, entries, patchRanges } = manifest;
  const bytes = [input.primary, ...input.secondaries].map((asset) => asset.bytes);
  assert.match(buildId, /^[a-f0-9]{64}$/);
  for (const [id, entry] of Object.entries(entries)) {
    assert.deepEqual(validateEntry(entry), entry);
    assert.equal(entry.sha256, sha256(bytes[id]));
    assert.equal(entry.byteLength, bytes[id].length);
    assert.equal(entry.buildId, buildId);
  }
  assert.deepEqual(entries[2].dependencies, [1]);
  assert.deepEqual(patchRanges[1], [{ table: 0, start: 1, count: 1 }]);
  assert.deepEqual(patchRanges[2], [{ table: 0, start: 2, count: 2 }]);
  assert.throws(() => { patchRanges[1][0].start = 0; }, TypeError);
  assert.throws(() => { entries[1].imports[0].module = "other"; }, TypeError);
  assert.equal(createSplitManifest([...audit].reverse(), metadata).buildId, buildId);
  assert.notEqual(createSplitManifest(audit, { ...metadata, abiRevision: 8 }).buildId, buildId);
  assert.notEqual(createSplitManifest(audit, {
    ...metadata, urls: { ...urls, primary: "https://assets.example/other.wasm" },
  }).buildId, buildId);
  const resolver = createAssetResolver(Object.values(entries), {
    fetch: (url) => {
      const id = Object.values(entries).find((entry) => entry.url === url).id;
      return new Response(bytes[id], { headers: { "Content-Type": "application/wasm" } });
    },
  });
  const [jq, yq] = await resolver.prepare(2);
  const [primary] = await resolver.prepare(0);
  const instance = new WebAssembly.Instance(primary);
  const { dispatch, memory, sp } = instance.exports;
  const eager = dispatch.get(0);
  new Uint8Array(memory.buffer)[7] = 42;
  const initialMemory = new Uint8Array(memory.buffer).slice();
  sp.value = 13;
  assert.equal(dispatch.get(1), null);
  assert.equal(dispatch.get(2), null);
  new WebAssembly.Instance(jq, { primary: instance.exports });
  assert.equal(typeof dispatch.get(1), "function");
  assert.equal(dispatch.get(2), null);
  const jqTarget = dispatch.get(1);
  new WebAssembly.Instance(yq, { primary: instance.exports });
  assert.equal(typeof dispatch.get(2), "function");
  assert.equal(dispatch.get(0), eager);
  assert.equal(dispatch.get(1), jqTarget);
  assert.deepEqual(new Uint8Array(memory.buffer), initialMemory);
  assert.equal(sp.value, 13);
});

const rejected = [
  ["foreign import module", { sideModule: "env" }, /m-jq: unexpected.*env.*dispatch/],
  ["unlisted primary import", { sideTableName: "other" }, /m-jq: unexpected.*primary.*other/],
  ["changed table limits", { sideTableSize: 3 }, /m-jq: import.*does not match/],
  ["changed mutable global", { sideResources: [imported("primary", "sp", 3, [0x7f, 0])] }, /m-jq: import.*sp.*does not match/],
  ["changed memory limits", { sideResources: [imported("primary", "memory", 2, [0, 2])] }, /m-jq: import.*memory.*does not match/],
  ["secondary start", { sideStart: section(8, [0]) }, /m-jq: secondary start function 0/],
  ["secondary memory", { sideMemory: memory }, /m-jq: secondary defines an extra memory/],
  ["active secondary data", { sideMemory: memory, sideData: section(11, [1, 0, 0x41, 0, 0x0b, 0]) },
    /m-jq: active secondary data segment 0 at wasm offset/],
  ["duplicate reserved slot", { placeholders: "table 0\n1:f1\n1:f2\n" }, /duplicate placeholder table 0 slot 1/],
  ["reserved slot out of bounds", { placeholders: "table 0\n4:f1\n2:f2\n" }, /table 0 slot 4 out of bounds/],
  ["non-null reserved slot", { primaryElems: [segment(1, 0)] }, /table 0 slot 1.*non-null.*f0/],
  ["duplicate patch", { jqSegments: [segment(1, 0), segment(1, 0)] }, /m-jq: duplicate patch table 0 slot 1/],
  ["cross-family duplicate patch", { yqSegments: [segment(1, 0)] }, /m-yq: duplicate patch table 0 slot 1.*m-jq/],
  ["patch out of bounds", { jqSegments: [segment(4, 0)] }, /m-jq: .*table 0 slot 4.*out of bounds/],
  ["unreserved patch", { jqSegments: [segment(0, 0)] }, /m-jq: unreserved patch table 0 slot 0/],
  ["missing patch", { placeholders: "table 0\n1:f1\n2:f2\n3:f2\n" }, /m-yq: missing patch for table 0 slot 3/],
  ["non-constant offset", { jqSegments: [[0, 0x41, 0, 0x41, 1, 0x6a, 0x0b, 1, 0]] }, /m-jq: element segment 0.*non-constant/],
  ["wrong patch owner", { placeholders: "table 0\n1:f2\n2:f1\n" }, /m-jq: wrong patch at table 0 slot 1.*m-yq:f2/],
  ["wrong patch type", { jqType: 1, jqCode: [0x41, 0] }, /m-jq: type mismatch for f1 at index 0/],
  ["wrong indirect call type", { primaryCode: [0x41, 1, 0x11, 1, 0, 0x1a] },
    /primary: function f0.*indirect call type mismatch at table 0 slot 1/],
  ["null patch", { jqSegments: [[4, 0x41, 1, 0x0b, 1, 0xd0, 0x70, 0x0b]] }, /m-jq: wrong patch.*got null/],
  ["table.set", { jqCode: [0x41, 0, 0xd0, 0x70, 0x26, 0] }, /m-jq: function f1.*table\.set for table 0/],
  ["table.grow", { jqCode: [0xd0, 0x70, 0x41, 1, 0xfc, 15, 0, 0x1a] }, /m-jq: function f1.*table\.grow for table 0/],
  ["table.fill", { primaryCode: [0x41, 0, 0xd0, 0x70, 0x41, 1, 0xfc, 17, 0] },
    /primary: function f0.*table\.fill for table 0/],
  ["table.copy", { jqCode: [0x41, 0, 0x41, 0, 0x41, 1, 0xfc, 14, 0, 0] }, /m-jq: function f1.*table\.copy for table 0/],
  ["table.init", { jqCode: [0x41, 0, 0x41, 0, 0x41, 1, 0xfc, 12, 0, 0] }, /m-jq: function f1.*table\.init for table 0/],
  ["unexplained function", { jqSymbols: "0:f3\n" }, /m-jq: unexplained function f3 at index 0/],
  ["missing symbol", { jqSymbols: "" }, /m-jq: incomplete function symbol map/],
];

for (const [name, options, witness] of rejected) {
  test(`rejects ${name} with a witness`, () => assert.throws(() => auditSplit(fixture(options)), witness));
}

test("distinguishes opcodes from bytes inside immediates", () => {
  assert.doesNotThrow(() => auditSplit(fixture({ jqCode: [0x41, 0x26, 0x1a, 0x43, 0xfc, 0x0f, 0x26, 0, 0x1a] })));
});

test("checks the generated trampoline behind an original export", () => {
  const input = fixture();
  input.namedWasm = wasm(types, functions(0, 0, 0), table, memory, global,
    section(7, vector([[...str("run"), 0, 1]])), code([], [], []), names);
  const primary = (slot) => wasm(types, functions(0, 0), table, memory, global,
    section(7, vector([exported("dispatch", 1), [...str("run"), 0, 1]])),
    code([], [0x41, slot, 0x11, 0, 0]));
  input.primary = { bytes: primary(1), symbols: "0:f0\n1:trampoline_f1\n" };
  assert.doesNotThrow(() => auditSplit(input));
  input.primary.bytes = primary(2);
  assert.throws(() => auditSplit(input), /trampoline trampoline_f1 has wrong target at table 0 slot 2/);
});

function twoTableFixture({ registrySize = 4, registryExport = 0, dispatchFirst = false,
  patchTable = dispatchFirst ? 0 : 1, jqTables = [], includeDispatch = true } = {}) {
  const input = fixture({ placeholders: "table 1\n1:f1\n2:f2\n" });
  const registryCall = [0x41, 1, 0x11, 1, 0, 0x1a];
  input.namedWasm = wasm(types, functions(1, 0, 0), table, memory,
    element(segment(1, 0)), code([0x41, 7], registryCall, []), names);
  input.primary.bytes = wasm(types, functions(1), section(4, vector([[0x70, 0, 4], [0x70, 0, 4]])), memory,
    section(7, vector([[...str("lazy_table"), 1, registryExport], [...str("lazy_table_75"), 1, 1]])),
    element(segment(1, 0)), code([0x41, 7]));
  const registry = imported("primary", "lazy_table", 1, [0x70, 0, registrySize]);
  const dispatch = imported("primary", "lazy_table_75", 1, [0x70, 0, 4]);
  const imports = includeDispatch ? (dispatchFirst ? [dispatch, registry] : [registry, dispatch]) : [registry];
  const secondaryRegistryCall = [0x41, 1, 0x11, 1, dispatchFirst ? 1 : 0, 0x1a];
  input.secondaries[0].bytes = wasm(types, section(2, vector(imports)),
    functions(0), jqTables, element([2, patchTable, 0x41, 1, 0x0b, 0, 1, 0]), code(secondaryRegistryCall));
  input.secondaries[1].bytes = wasm(types, section(2, vector([dispatch])),
    functions(0), element(segment(2, 0)), code([]));
  input.allowedImports = {
    "m-jq": [{ name: "lazy_table", kind: "table" }, { name: "lazy_table_75", kind: "table" }],
    "m-yq": [{ name: "lazy_table_75", kind: "table" }],
  };
  return input;
}

test("audits v132 secondary imports of both the original and dispatch tables", () => {
  const input = twoTableFixture();
  const audit = auditSplit(input);
  assert.equal(audit[1].dispatchImport, "lazy_table_75");
  assert.equal(audit[2].dispatchImport, "lazy_table_75");
  assert(Object.isFrozen(audit[1]));
  assert.deepEqual(audit[1].patchRanges, [{ table: 1, start: 1, count: 1 }]);
  assert.deepEqual(audit[2].patchRanges, [{ table: 1, start: 2, count: 1 }]);
  const primary = new WebAssembly.Instance(new WebAssembly.Module(input.primary.bytes)).exports;
  const registryEntry = primary.lazy_table.get(1);
  assert.equal(primary.lazy_table_75.get(1), null);
  for (const { bytes } of input.secondaries) new WebAssembly.Instance(new WebAssembly.Module(bytes), { primary });
  assert.equal(primary.lazy_table.get(1), registryEntry);
  assert.doesNotThrow(() => primary.lazy_table_75.get(1)());
  assert.equal(typeof primary.lazy_table_75.get(2), "function");
});

test("identifies the dispatch import when the registry follows it", () => {
  const [, jq] = auditSplit(twoTableFixture({ dispatchFirst: true }));
  assert.deepEqual(jq.imports.map(({ name }) => name), ["lazy_table_75", "lazy_table"]);
  assert.equal(jq.dispatchImport, "lazy_table_75");
  assert.deepEqual(jq.patchRanges, [{ table: 1, start: 1, count: 1 }]);
});

test("reports imported and local table counts when a secondary defines a table", () => {
  assert.throws(() => auditSplit(twoTableFixture({ jqTables: table })),
    /m-jq: expected one imported dispatch table.*"tables":3,"importedTables":2,"localTables":1.*"name":"lazy_table_75","index":1,"primaryTable":1/);
});

test("checks the descriptor of the original table as well as the dispatch table", () => {
  assert.throws(() => auditSplit(twoTableFixture({ registrySize: 3 })),
    /m-jq: import \["primary","lazy_table","table"\] does not match/);
});

test("rejects an allowlisted original table in place of the dispatch table", () => {
  assert.throws(() => auditSplit(twoTableFixture({ includeDispatch: false, patchTable: 0 })),
    /m-jq: expected one imported dispatch table.*"dispatchTable":1.*"name":"lazy_table","index":0,"primaryTable":0/);
});

test("rejects two imports that alias the same primary dispatch table", () => {
  assert.throws(() => auditSplit(twoTableFixture({ registryExport: 1 })),
    /m-jq: expected one imported dispatch table.*"name":"lazy_table","index":0,"primaryTable":1.*"name":"lazy_table_75","index":1,"primaryTable":1/);
});

test("rejects a patch to the original table even when the dispatch table is also imported", () => {
  assert.throws(() => auditSplit(twoTableFixture({ patchTable: 0 })), /m-jq: unreserved patch table 0 slot 1/);
});

test("rejects skipped and empty output families", () => {
  const input = fixture();
  assert.throws(() => auditSplit({ ...input, secondaries: input.secondaries.slice(0, 1) }), /m-yq: skipped output group/);
  input.secondaries[0] = {
    name: "m-jq", symbols: "",
    bytes: wasm(section(2, vector([imported("primary", "dispatch", 1, [0x70, 0, 4])]))),
  };
  assert.throws(() => auditSplit(input), /m-jq: empty output group/);
});
