import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildSplitPackPlan, stageSplitPack } from "../../tools/lazy/pack.mjs";
import { validateSplitPack } from "../../tools/lazy/validate-pack.mjs";

const monolith = "dist/js/kernel/kernel.core.wasm";
const splitDir = "dist/js/split";
const glue = "dist/js/helper/helper.core.wasm";
const names = ["primary", "m-jq", "m-yq"];
const splitFiles = names.map((name) => `${splitDir}/${name}.wasm`);
const bytes = Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0);
const repo = fileURLToPath(new URL("../../", import.meta.url));

function fixture(t) {
  const root = mkdtempSync(join(repo, "tmp/lazy-pack-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  function write(file, contents = bytes) {
    const target = join(root, file);
    mkdirSync(dirname(target), { recursive: true });
    writeFileSync(target, contents);
  }
  const manifest = { assets: {} };
  for (const [id, name] of names.entries()) {
    const file = `${name}.wasm`;
    const source = Uint8Array.of(...bytes, 0, 3, 1, 120, id);
    write(`${splitDir}/${file}`, source);
    manifest.assets[name] = {
      id, file, byteLength: source.byteLength, sha256: createHash("sha256").update(source).digest("hex"),
      imports: [], exports: [],
    };
  }
  const files = ["package.json", monolith, "dist/js/index.js", "README.md"];
  write("package.json", '{"type":"module"}');
  write("dist/js/index.js", 'export const core = new URL("./split/primary.wasm", import.meta.url);');
  write("README.md", "# Fixture");
  const pack = { files, splitFiles, splitDir, manifest };
  const plan = buildSplitPackPlan(pack);
  write(glue);
  const expectedFiles = [...plan.files, glue];
  return { root, pack, expectedFiles, write, validate: (options) => validateSplitPack(root, {
    splitDir, manifest, expectedFiles, ...options,
  }) };
}

function hashNonSplitFiles(root, expectedFiles) {
  return new Map(expectedFiles.filter((file) => !splitFiles.includes(file)).map((file) => {
    const source = readFileSync(join(root, file));
    return [file, { byteLength: source.byteLength, sha256: createHash("sha256").update(source).digest("hex") }];
  }));
}

test("the plan replaces only the root monolith with sorted split files", (t) => {
  const { pack } = fixture(t);
  const plan = buildSplitPackPlan(pack);
  assert.deepEqual(plan, {
    files: [...pack.files.filter((file) => file !== monolith), ...splitFiles].sort(),
    splitFiles: [...splitFiles].sort(),
    splitDir,
  });
  assert.ok(pack.files.includes(monolith));
});

test("split package metadata is staged beneath the worktree tmp directory", (t) => {
  const { root, pack } = fixture(t);
  const stage = join(root, "stage");
  const path = stageSplitPack(pack, stage);
  assert.equal(path, join(stage, "split-pack.json"));
  assert.deepEqual(JSON.parse(readFileSync(path, "utf8")), { ...buildSplitPackPlan(pack), manifest: pack.manifest });
  assert.throws(() => stageSplitPack(pack, "dist"), /under the worktree's tmp directory/);
  symlinkSync(root, join(stage, "alias"));
  assert.throws(() => stageSplitPack(pack, join(stage, "alias", "nested")), /invalid staging directory component/);
});

test("the plan rejects missing, extra, duplicate, misplaced, and non-literal paths", (t) => {
  const { pack } = fixture(t);
  const [primary, jq] = splitFiles;
  for (const [override, error] of [
    [{ splitFiles: splitFiles.slice(1) }, /Missing split file/],
    [{ splitFiles: [...splitFiles, `${splitDir}/extra.wasm`] }, /Unlisted split file/],
    [{ splitFiles: [...splitFiles, primary] }, /Duplicate split file/],
    [{ splitFiles: [...splitFiles, "dist/js/elsewhere/primary.wasm"] }, /wrong split directory/],
    [{ splitFiles: [...splitFiles, `${splitDir}/*.wasm`] }, /literal package path/],
    [{ files: [...pack.files, "dist/**"] }, /literal package path/],
    [{ files: [...pack.files, monolith] }, /Duplicate root file/],
    [{ files: [...pack.files, "dist/js/elsewhere/primary.wasm"] }, /Duplicate primary outside the split directory/],
    [{ files: [...pack.files, "dist/js/other.wasm"] }, /Unexpected file/],
    [{ files: [...pack.files, "dist/js"] }, /Unexpected file/],
    [{ files: [...pack.files, "dist/kernel.component.wasm"] }, /JCO file/],
    [{ files: [...pack.files, "dist/js/jco/kernel.js"] }, /JCO file/],
    [{ files: [...pack.files, jq] }, /Unexpected file/],
  ]) {
    assert.throws(() => buildSplitPackPlan({ ...pack, ...override }), error);
  }
  const manifest = structuredClone(pack.manifest);
  manifest.assets["m-jq"].file = "../split/m-jq.wasm";
  assert.throws(() => buildSplitPackPlan({ ...pack, manifest }), /literal split asset filename/);
});

test("the exact split package passes without bundled Wasm literals", (t) => {
  const { validate, expectedFiles } = fixture(t);
  assert.deepEqual(validate(), { ok: true, checkedFiles: [...expectedFiles].sort(), splitFiles: [...splitFiles].sort() });
});

test("the plan and validator reject duplicate and invalid split asset IDs", (t) => {
  const { pack, validate } = fixture(t);
  for (const id of [pack.manifest.assets.primary.id, -1, 1.5, "1", undefined, Number.MAX_SAFE_INTEGER + 1]) {
    pack.manifest.assets["m-jq"].id = id;
    assert.throws(() => buildSplitPackPlan(pack), /Invalid or duplicate split asset ID/);
    assert.throws(() => validate(), /Invalid or duplicate split asset ID/);
  }
});

test("the validator accepts complete non-split hashes as a record or Map", (t) => {
  const { root, expectedFiles, validate } = fixture(t);
  const expectedHashes = hashNonSplitFiles(root, expectedFiles);
  assert.equal(validate({ expectedHashes }).ok, true);
  assert.equal(validate({ expectedHashes: Object.fromEntries(expectedHashes) }).ok, true);
});

for (const file of ["dist/js/index.js", glue, "README.md"]) {
  test(`validator detects a same-length mutation in ${file} with expected hashes`, (t) => {
    const { root, expectedFiles, validate, write } = fixture(t);
    const expectedHashes = hashNonSplitFiles(root, expectedFiles);
    const source = readFileSync(join(root, file));
    const offset = file.endsWith(".js") ? source.indexOf("core") : source.length - 1;
    source[offset] ^= 1;
    write(file, source);
    assert.equal(validate().ok, true);
    assert.throws(() => validate({ expectedHashes }), { message: `Non-split file SHA-256 mismatch: ${file}` });
  });
}

test("the validator rejects missing, malformed, and stale non-split hash metadata", (t) => {
  const { root, expectedFiles, validate } = fixture(t);
  const expectedHashes = Object.fromEntries(hashNonSplitFiles(root, expectedFiles));
  const readme = expectedHashes["README.md"];
  delete expectedHashes["README.md"];
  assert.throws(() => validate({ expectedHashes }), /Missing non-split file integrity metadata: README\.md/);
  for (const malformed of [null, {}, { ...readme, byteLength: -1 }, { ...readme, sha256: "invalid" }]) {
    expectedHashes["README.md"] = malformed;
    assert.throws(() => validate({ expectedHashes }), /Invalid non-split file integrity metadata: README\.md/);
  }
  expectedHashes["README.md"] = { ...readme, byteLength: readme.byteLength + 1 };
  assert.throws(() => validate({ expectedHashes }), /Non-split file byte length mismatch: README\.md/);
});

test("the validator allows 999 base64 characters and rejects longer base64 or base64url runs", (t) => {
  const { validate, write } = fixture(t);
  const short = "A".repeat(999);
  write("dist/js/index.js", `export const x = "${short}";`);
  assert.equal(validate().ok, true);
  for (const literal of [`${short}A`, `${short}-${short}_${short}`]) {
    write("dist/js/index.js", `export const x = "${literal}";`);
    assert.throws(() => validate(), /long base64 literal/);
  }
});

test("the validator rejects whitespace-prefixed data URLs with every quote type", (t) => {
  const { validate, write } = fixture(t);
  for (const quote of ['"', "'", "`"]) {
    for (const url of ["data:text/plain,hello", "data:application/octet-stream;base64,AGFzbQ=="]) {
      write("dist/js/index.js", `export const x = ${quote} ${url}${quote};`);
      assert.throws(() => validate(), /data URL/);
    }
  }
});

test("the validator allows data properties in objects and destructuring", (t) => {
  const { validate, write } = fixture(t);
  for (const source of [
    "async function ye(e,t,{data:n,offset:r,truncate:i,mode:a,mtimeMs:o}) {}",
    "const x = {data:1,other:2};",
    "const x = {data:123,other:2};",
    "const x = {data:value,next:3};",
    "const x = { data: value, next: 3 };",
  ]) {
    write("dist/js/index.js", source);
    assert.equal(validate().ok, true, source);
  }
});

test("the validator rejects quoted and bare data URLs", (t) => {
  const { validate, write } = fixture(t);
  for (const source of [
    '"data:text/plain,hi"',
    "'data:application/wasm;base64,AA=='",
    "` data:text/html,x`",
    "`  data:${payload}`",
    'new URL("  data:,")',
    '"data:,hello"',
    "data:application/wasm",
    "DATA:APPLICATION/WASM",
    "data:text/plain,hi",
    "data:text/plain;base64,AA==",
    "data:image/png;base64,AAAA",
    "data:application/octet-stream;base64,AAAA",
    "data:;base64,AAAA",
    "data:;charset=UTF-8,hello",
    "data:,hello",
  ]) {
    write("dist/js/index.js", source);
    assert.throws(() => validate(), /data URL/, source);
  }
});

test("the validator rejects a symlinked package root", (t) => {
  const { root, pack, expectedFiles } = fixture(t);
  const alias = join(root, "alias");
  symlinkSync(root, alias, "dir");
  assert.throws(() => validateSplitPack(alias, { ...pack, expectedFiles }), /Package root must be a directory without symlinks/);
});

for (const [name, mutate, error] of [
  ["deleted split file", ({ root }) => rmSync(join(root, splitFiles[1])), /Missing package file:.*m-jq\.wasm/],
  ["unlisted split Wasm", ({ write }) => write(`${splitDir}/extra.wasm`), /Unlisted split file/],
  ["unlisted split non-Wasm", ({ write }) => write(`${splitDir}/extra.txt`, "extra"), /Unlisted split file/],
  ["duplicate primary", ({ write }) => write("dist/js/elsewhere/primary.wasm"), /Duplicate primary/],
  ["mutated secondary", ({ root, write }) => {
    const source = readFileSync(join(root, splitFiles[1]));
    source[source.length - 1] ^= 1;
    write(splitFiles[1], source);
  }, /SHA-256 mismatch/],
  ["stale manifest length", ({ pack }) => pack.manifest.assets["m-jq"].byteLength++, /byte length mismatch/],
  ["Wasm data URL", ({ write }) => write("dist/js/index.js", 'export const x = "data:application/wasm;base64,AAAA";'), /data URL/],
  ["other data URL", ({ write }) => write("dist/js/index.js", 'export const x = "data:text/plain,hello";'), /data URL/],
  ["symlink in the split directory", ({ root }) => {
    const file = join(root, splitFiles[1]);
    rmSync(file);
    symlinkSync(join(root, splitFiles[0]), file);
  }, /Symlink/],
  ["symlink outside the split directory", ({ root }) => symlinkSync(join(root, "README.md"), join(root, "extra")), /Symlink/],
  ["root monolith alongside split assets", ({ write }) => write(monolith), /Root monolith/],
  ["unlisted file outside the split directory", ({ write }) => write("unlisted.txt", "extra"), /Unexpected package file/],
  ["a second core in the same glue directory", ({ write, expectedFiles }) => {
    const file = "dist/js/helper/second.core.wasm";
    write(file);
    expectedFiles.push(file);
  }, /Expected one .wasm in glue directory/],
]) {
  test(`validator rejects ${name}`, (t) => {
    const state = fixture(t);
    mutate(state);
    assert.throws(state.validate, error);
  });
}
