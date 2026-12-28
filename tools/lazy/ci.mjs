import assert from "node:assert/strict";
import { lstatSync, mkdirSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { readJson, repoRoot, sha256File } from "../lib.mjs";
import { runSplitSmoke } from "./smoke.mjs";
import { resolveStageDir } from "./stage.mjs";

function snapshot(path) {
  const entry = lstatSync(path, { throwIfNoEntry: false });
  if (!entry) return null;
  if (entry.isFile()) return sha256File(path);
  if (entry.isDirectory()) {
    return readdirSync(path).sort().map((name) => [name, snapshot(join(path, name))]);
  }
  throw new Error(`unexpected entry in default release paths: ${path}`);
}

function assertCleanStage() {
  const stage = resolveStageDir();
  if (readdirSync(stage).length !== 0) {
    throw new Error(`pilot staging directory must be empty: ${stage}`);
  }
}

function pilotSmoke() {
  mkdirSync(resolveStageDir(), { recursive: true });
  assertCleanStage();
  const { files } = readJson(join(repoRoot, "package.json"));
  const releasePaths = ["dist", "package.json", "README.md", "LICENSE", ...files.filter((path) => !path.startsWith("dist/"))];
  const before = releasePaths.map((path) => snapshot(join(repoRoot, path)));

  const version = runSplitSmoke();

  assertCleanStage();
  for (const [index, path] of releasePaths.entries()) {
    assert.deepEqual(snapshot(join(repoRoot, path)), before[index], `default release path changed: ${path}`);
  }
  console.log(`${version}: pilot staging is clean and default release bytes are unchanged`);
}

const args = process.argv.slice(2);
switch (args.length === 1 ? args[0] : undefined) {
  case "--mode=pilot-smoke":
    pilotSmoke();
    break;
  default:
    console.error("Usage: node tools/lazy/ci.mjs --mode=pilot-smoke");
    process.exitCode = 1;
}
