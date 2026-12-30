import assert from "node:assert/strict";
import { join } from "node:path";
import { test } from "node:test";
import { bundledSplitBrowserEntry, flattenShared } from "../../tools/bundle.mjs";
import { renderSplitBrowserAssets, renderSplitBrowserEntry, validateLiteralBrowserAssets } from "../../tools/lazy/entries.mjs";
import { splitBrowserManifestOf, splitEntryPaths } from "../../tools/lazy/stage.mjs";

const table = { module: "primary", name: "dispatch", kind: "table" };
const config = { eagerPrefixes: [], groups: [
  { name: "m-jq", commands: ["jq"], symbolPrefixes: ["fixture::jq"], dependsOn: [] },
  { name: "m-yq", commands: ["yq"], symbolPrefixes: ["fixture::yq"], dependsOn: ["m-jq"] },
] };
const audit = ["primary", "m-jq", "m-yq"].map((name, index) => ({
  name, byteLength: 8, sha256: "a".repeat(64), exports: [], imports: index ? [table] : [],
  dispatchImport: index ? table.name : undefined,
  patchRanges: index ? [{ start: index, count: 1 }] : [],
}));
const manifest = splitBrowserManifestOf(config, audit, { buildId: "test", abiRevision: 1 });

test("staging maps audited asset IDs to a literal URL for each declared file", () => {
  const literal = renderSplitBrowserAssets(manifest);
  assert.equal(literal, `{
  primary: new URL("./split/primary.wasm", import.meta.url),
  "m-jq": new URL("./split/m-jq.wasm", import.meta.url),
  "m-yq": new URL("./split/m-yq.wasm", import.meta.url),
}`);
  assert.equal(manifest.assets.primary.id, 0);
  assert.deepEqual(manifest.assets["m-yq"].dependencies, [manifest.assets["m-jq"].id]);
  assert.equal(manifest.installer.groups[1].assetId, manifest.assets["m-yq"].id);
  assert.throws(() => splitBrowserManifestOf(config, audit.slice(1), { buildId: "test", abiRevision: 1 }), /audited primary/);
  validateLiteralBrowserAssets(literal, manifest);
  validateLiteralBrowserAssets(renderSplitBrowserEntry(manifest), manifest);
});

test("validation refuses data URLs, missing or undeclared files, and dynamic expressions", () => {
  const code = renderSplitBrowserEntry(manifest);
  for (const variant of [
    code.replace('"tdispatch"', '"fdispatch"'),
    code.replace(/^const manifest = .*;$/m, `const manifest = ${JSON.stringify(manifest)};`),
    code.replace("./split/primary.wasm", "data:application/wasm;base64,AAAA"),
    code.replace(/^.*"m-jq": new URL.*\n/m, ""),
    code.replace("./split/m-yq.wasm", "./split/m-extra.wasm"),
    code.replace('"./split/m-yq.wasm"', '"./split/" + name + ".wasm"'),
    code.replace('"./split/m-yq.wasm"', '"./split/*.wasm"'),
    code.replace('  "m-yq": new URL', '  // "m-yq": new URL'),
    `${code}new URL("./split/m-extra.wasm", import.meta.url);`,
  ]) assert.throws(() => validateLiteralBrowserAssets(variant, manifest), /split browser/i);
});

test("the embedded encoding preserves descriptor names and refuses inconsistent installer imports", () => {
  const candidate = structuredClone(manifest);
  const name = 'quote":\0雪;data:';
  const module = 'host:\0雪';
  const primaryImport = { module: "primary", name: "function" + name, kind: "function" };
  candidate.assets.primary.imports = [{ module, name, kind: "function" }, primaryImport];
  candidate.assets.primary.exports = ["function", "memory", "table", "global", "tag"].map((kind) => ({
    kind, name: kind + name,
  }));
  candidate.assets.primary.exports.push({ name: table.name, kind: table.kind });
  candidate.assets["m-jq"].imports.push({ ...table, module }, { ...primaryImport, kind: "global" });
  candidate.installer.groups[0].imports = structuredClone(candidate.assets["m-jq"].imports);
  const code = renderSplitBrowserEntry(candidate);
  const embedded = JSON.parse(code.match(/^const manifest = ([^\n]+);$/m)[1]);
  assert.deepEqual(embedded.assets.primary.imports, [[module, `f${name}`], `f${primaryImport.name}`]);
  assert.deepEqual(embedded.assets.primary.exports, ["f", "m", "t", "g", "x", "t"].map((prefix, index) =>
    prefix + candidate.assets.primary.exports[index].name));
  assert.deepEqual(embedded.assets["m-jq"].imports, [5, [module, "tdispatch"], `g${primaryImport.name}`]);
  assert.throws(() => validateLiteralBrowserAssets(
    code.replace('"imports":[5,', '"imports":["tdispatch",'), candidate), /split browser/i);
  assert.ok(embedded.installer.groups.every((group) => !Object.hasOwn(group, "imports")));

  candidate.installer.groups[0].imports[1].kind = "function";
  assert.throws(() => renderSplitBrowserEntry(candidate), /Installer imports must match/);
});

test("shared bundles reject import.meta while the dedicated split browser entry preserves literals", () => {
  const { browserEntry, assetsDir } = splitEntryPaths();
  const legacy = join(assetsDir, "..", "browser.js");
  const candidate = bundledSplitBrowserEntry(browserEntry, legacy, manifest);
  assert.equal(candidate, renderSplitBrowserEntry(manifest));
  assert.match(candidate, /import \{ createSplitBrowserFacade \} from "\.\/browser-split-loader\.js"/);
  validateLiteralBrowserAssets(candidate, manifest);
  assert.throws(() => splitEntryPaths("../outside"), /under the worktree/);

  const file = "/fixture/shared.js";
  for (const src of [
    `export const assets = ${renderSplitBrowserAssets(manifest)};`,
    "export const base = import /* comment */ . meta.url;",
  ]) {
    const modules = new Map([[file, { file, src, imports: [] }]]);
    assert.throws(() => flattenShared(modules, [file], "/fixture"), /import\.meta cannot be bundled/);
  }
});
