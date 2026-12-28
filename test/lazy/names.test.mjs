import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { parseWasm } from "../../tools/wasm-sections.mjs";
import { recoverNames } from "../../tools/lazy/names.mjs";
import { resolveStageDir, writeStageManifest } from "../../tools/lazy/stage.mjs";

const header = Buffer.from("0061736d01000000", "hex");
const root = fileURLToPath(new URL("../../", import.meta.url));
const text = (string) => [Buffer.byteLength(string), ...Buffer.from(string)];
const section = (id, payload) => Buffer.from([id, payload.length, ...payload]);
const custom = (name, payload) => section(0, [...text(name), ...payload]);
const wasm = (parts) => Buffer.concat([header, ...parts]);
const nameEntries = [[0, "host_import"], [1, "crate::jq"], [2, "crate::yq"]];
const namePayload = (entries) => [entries.length, ...entries.flatMap(([index, name]) => [index, ...text(name)])];
const functionNames = (entries) => section(1, namePayload(entries));
const nameSection = (entries = nameEntries) => custom("name", functionNames(entries));

function coreSections({ type = 0x7f, exportName = "jq", constant = 1, data = 0x61 } = {}) {
  return [
    section(1, [2, 0x60, 0, 0, 0x60, 1, type, 0]),
    section(2, [2, ...text("env"), ...text("mem"), 2, 0, 1, ...text("env"), ...text("call"), 0, 0]),
    section(3, [2, 0, 0]),
    section(7, [1, ...text(exportName), 0, 1]),
    section(10, [2, 5, 0, 0x41, constant, 0x1a, 0x0b, 2, 0, 0x0b]),
    section(11, [1, 0, 0x41, 0, 0x0b, 1, data]),
  ];
}

test("recovers final defined indices and appends a temporary label section", () => {
  const sections = coreSections();
  const release = wasm(sections);
  const twin = wasm([...sections, nameSection()]);
  const releaseBefore = Buffer.from(release);
  const twinBefore = Buffer.from(twin);
  const result = recoverNames(release, twin);
  assert.deepEqual(result.map.labels, { 1: "f0", 2: "f1" });
  assert.deepEqual(result.map.names, { 1: "crate::jq", 2: "crate::yq" });
  assert.equal(result.map.nonDebugHash, createHash("sha256").update(release).digest("hex"));
  assert.deepEqual(JSON.parse(JSON.stringify(result.map)), result.map);
  assert.deepEqual(result.namedWasm.subarray(0, release.length), release);
  const module = new WebAssembly.Module(result.namedWasm);
  assert.equal(WebAssembly.Module.customSections(module, "name").length, 1);
  assert.deepEqual(parseWasm(result.namedWasm).functions.map(({ index, rawName }) => [index, rawName]), [[1, "f0"], [2, "f1"]]);
  assert.deepEqual(release, releaseBefore);
  assert.deepEqual(twin, twinBefore);
  assert.deepEqual(recoverNames(new Uint8Array(release), twin), result);
  assert.deepEqual(recoverNames(release, wasm([...sections, nameSection(nameEntries.slice(1))])), result);
});

for (const [description, id, options, sectionIndex, byte] of [
  ["type", 1, { type: 0x7e }, 0, 8],
  ["export", 7, { exportName: "yq" }, 3, 4],
  ["code", 10, { constant: 2 }, 4, 6],
  ["data", 11, { data: 0x62 }, 5, 8],
]) {
  test(`reports the first differing byte in the ${description} section`, () => {
    const sections = coreSections();
    const offset = wasm(sections.slice(0, sectionIndex)).length + byte;
    const debug = custom(".debug_info", [0]);
    const twin = wasm([debug, ...coreSections(options)]);
    assert.throws(() => recoverNames(wasm(sections), twin), {
      message: `non-debug mismatch: release section ID ${id} at offset ${offset}, twin section ID ${id} at offset ${offset + debug.length}`,
    });
  });
}

test("rejects section reordering, omissions and changes to size encodings", () => {
  const sections = coreSections();
  const release = wasm(sections);
  const reordered = wasm([sections[1], sections[0], ...sections.slice(2)]);
  assert.throws(() => recoverNames(release, reordered), /release section ID 1 at offset 8, twin section ID 2 at offset 8/);
  assert.throws(() => recoverNames(release, wasm(sections.slice(0, -1))), /release section ID 11 at offset \d+, twin end at offset \d+/);

  const [type, ...rest] = sections;
  const padded = Buffer.from([1, type[1] | 0x80, 0, ...type.subarray(2)]);
  const twin = wasm([padded, ...rest, nameSection()]);
  assert.equal(WebAssembly.validate(twin), true);
  assert.throws(() => recoverNames(release, twin), /release section ID 1 at offset 9, twin section ID 1 at offset 9/);
});

test("ignores debug metadata and compares every other custom section", () => {
  const sections = coreSections();
  const metadata = custom("target_features", [0]);
  const plain = wasm([...sections, metadata]);
  const release = wasm([custom(".debug_info", [1]), ...sections, nameSection(), metadata]);
  const twin = wasm([...sections, custom(".debug_line", [2]), metadata, nameSection()]);
  const { namedWasm, map } = recoverNames(release, twin);
  assert.deepEqual(map, recoverNames(plain, twin).map);
  const module = new WebAssembly.Module(namedWasm);
  assert.equal(WebAssembly.Module.customSections(module, "name").length, 1);
  assert.deepEqual(Buffer.from(WebAssembly.Module.customSections(module, ".debug_info")[0]), Buffer.from([1]));
  for (const name of ["target_features", "producers", "linking", "debug_config"]) {
    const left = wasm([...sections, custom(name, [0])]);
    const right = wasm([...sections, custom(name, [1]), nameSection()]);
    assert.throws(() => recoverNames(left, right), /non-debug mismatch: release section ID 0 at offset \d+/);
  }
});

test("rejects missing, duplicate, ambiguous and out-of-bounds names", () => {
  const sections = coreSections();
  const release = wasm(sections);
  for (const [entries, error] of [
    [[[0, "import"], [1, "jq"]], /missing function name for defined index 2/],
    [[[1, "jq"], [2, ""]], /missing function name for defined index 2/],
    [[[1, "jq"], [1, "jq"], [2, "yq"]], /duplicate function name index 1/],
    [[[1, "jq"], [2, "jq"]], /ambiguous function name "jq" at indices 1 and 2/],
    [[[1, "jq"], [2, "yq"], [3, "extra"]], /out-of-bounds function name index 3/],
  ]) {
    assert.throws(() => recoverNames(release, wasm([...sections, nameSection(entries)])), error);
  }
  const twice = custom("name", [...functionNames(nameEntries), ...functionNames(nameEntries)]);
  assert.throws(() => recoverNames(release, wasm([...sections, twice])), /duplicate function name subsection 1/);
  assert.throws(() => recoverNames(release, wasm([...sections, nameSection(), nameSection()])), /exactly one name custom section/);
  assert.throws(() => recoverNames(release, wasm([...sections, custom("name", [0, 1, 0])])), /missing function name subsection 1/);
});

test("rejects invalid wasm framing and malformed name entries", () => {
  const sections = coreSections();
  const release = wasm(sections);
  assert.throws(() => recoverNames(release, Buffer.from("0061736d0d000100", "hex")), /core header at offset 0/);
  assert.throws(() => recoverNames(release, wasm([...sections, Buffer.from([0, 0x80, 0x80, 0x80, 0x80, 0x10])])), /section ID 0 at offset \d+: invalid wasm u32/);
  assert.throws(() => recoverNames(release, wasm([...sections, Buffer.from([0, 4, 1])])), /section ID 0 at offset \d+: wasm field overruns/);
  assert.throws(() => recoverNames(release, wasm([...sections, custom("name", [1, 2, 1, 1, 2, 1, 0])])), /read past end/);
  const invalidUtf8 = custom("name", section(1, [1, 1, 1, 0xff]));
  assert.throws(() => recoverNames(release, wasm([...sections, invalidUtf8])), /UTF-8/);
});

test("resolves staging under worktree tmp and rejects release and system paths", () => {
  assert.equal(resolveStageDir(), join(root, "tmp/lazy/pkg"));
  for (const path of ["/tmp", "/tmp/lazy/pkg", "dist", "dist/test", "packages/bash-jco", "packages/bash-jco/dist", "tmp/../dist"]) {
    assert.throws(() => resolveStageDir(path), /under the worktree's tmp directory/);
    assert.throws(() => writeStageManifest("manifest.json", {}, path), /under the worktree's tmp directory/);
  }
});

test("writes an isolated JSON manifest and rejects traversals and symlink directories", (t) => {
  const fixture = mkdtempSync(join(root, "tmp/lazy-stage-test-"));
  t.after(() => rmSync(fixture, { recursive: true, force: true }));
  const stage = join(fixture, "pkg");
  const path = writeStageManifest("manifest.json", { label: "f0" }, stage);
  assert.equal(path, join(stage, "manifest.json"));
  assert.equal(readFileSync(path, "utf8"), '{\n  "label": "f0"\n}\n');
  writeStageManifest("manifest.json", { label: "f1" }, stage);
  assert.deepEqual(JSON.parse(readFileSync(path, "utf8")), { label: "f1" });
  assert.deepEqual(readdirSync(stage), ["manifest.json"]);
  assert.throws(() => writeStageManifest("../manifest.json", {}, stage), /single path component/);
  const alias = join(fixture, "alias");
  symlinkSync(join(root, "packages/bash-jco"), alias);
  assert.throws(() => writeStageManifest("manifest.json", {}, join(alias, "dist")), /invalid staging directory component/);
});
