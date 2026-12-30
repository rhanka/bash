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
    code.replace("./split/primary.wasm", "data:application/wasm;base64,AAAA"),
    code.replace(/^.*"m-jq": new URL.*\n/m, ""),
    code.replace("./split/m-yq.wasm", "./split/m-extra.wasm"),
    code.replace('"./split/m-yq.wasm"', '"./split/" + name + ".wasm"'),
    code.replace('"./split/m-yq.wasm"', '"./split/*.wasm"'),
    code.replace('  "m-yq": new URL', '  // "m-yq": new URL'),
    `${code}new URL("./split/m-extra.wasm", import.meta.url);`,
  ]) assert.throws(() => validateLiteralBrowserAssets(variant, manifest), /split browser/i);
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
