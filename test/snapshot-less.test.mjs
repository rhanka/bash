// SZ-A9: the snapshot-less kernel (tools/build.mjs with SZ_NO_SNAPSHOT=1) must behave
// exactly like the snapshot kernel on echo, a function and a pipeline, and be smaller
// and gzip-smaller. Host path already handles both variants: binding.js exposes
// _util.restoreDefault only when __restore_default exists, and facade falls back to
// the ordinary setup when it is missing (OD12 measurement).
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { join } from "node:path";
import { createFacade } from "../host/core/facade.js";
import { INTERNAL } from "../host/core/instance.js";
import { nodeLoader } from "../host/node/load.js";
import { repoRoot } from "./helpers.mjs";

const plainPath = join(repoRoot, "tmp", "no-snapshot", "js", "kernel", "kernel.core.wasm");
const snapPath = join(repoRoot, "dist", "js", "kernel", "kernel.core.wasm");
// make check does not build the plain variant (one extra kernel link); the CI bench builds it. Run
// SZ_NO_SNAPSHOT=1 node tools/build.mjs first, or set SZ_REQUIRE_PLAIN=1 to fail instead of skipping.
const skip = !existsSync(plainPath) && !process.env.SZ_REQUIRE_PLAIN && "plain kernel not built (SZ_NO_SNAPSHOT=1 node tools/build.mjs)";

const loaderFor = (mod) => ({ ...nodeLoader, syncModule: () => mod, asyncModule: () => Promise.resolve(mod), precompile: () => Promise.resolve() });

function requireBuilt(path, label) {
  assert.ok(existsSync(path), `${label} missing at ${path}; run with SZ_NO_SNAPSHOT=1 node tools/build.mjs for the plain kernel (node tools/build.mjs for the snapshot kernel)`);
  return new WebAssembly.Module(readFileSync(path));
}

async function runAll(mod, source) {
  const { Bash } = createFacade(loaderFor(mod));
  const bash = new Bash();
  return bash.exec(source);
}

test("plain kernel has no restore export and uses the ordinary setup", { skip }, async () => {
  requireBuilt(snapPath, "snapshot kernel");
  const plain = requireBuilt(plainPath, "plain kernel");
  const inst = new WebAssembly.Instance(plain, {
    "[export]sentropic:bash/engine@0.1.0-draft": {
      "[resource-new]vfs": () => 1, "[resource-drop]vfs": () => {},
      "[resource-new]shell": () => 2, "[resource-drop]shell": () => {},
      "[resource-new]fiber": () => 3, "[resource-drop]fiber": () => {},
    },
  });
  assert.equal(typeof inst.exports.__restore_default, "undefined", "plain kernel must not carry __restore_default");
  const { Bash } = createFacade(loaderFor(plain));
  let seen = null;
  const bash = new Bash({ [INTERNAL]: { inspect: (s) => { seen = s; }, snapshotCapture: true } });
  const calls = seen.calls.filter((c) => c === "__restore_default" || c === "configure");
  assert.deepEqual(calls, ["configure"], "plain kernel goes through configure");
});

test("echo, function and pipeline are identical between variants", { skip }, async () => {
  const plain = requireBuilt(plainPath, "plain kernel");
  const snap = requireBuilt(snapPath, "snapshot kernel");
  for (const [label, src] of [
    ["echo", "echo hi"],
    ["function", "f() { echo fn-out; }; f"],
    ["pipeline", "echo m1c-probe | wc -c"],
  ]) {
    const a = await runAll(plain, src);
    const b = await runAll(snap, src);
    assert.deepEqual(a, b, `${label} mismatch between plain and snapshot`);
    assert.equal(a.exitCode, 0, label);
  }
  assert.equal((await runAll(plain, "echo hi")).stdout, "hi\n");
  assert.equal((await runAll(snap, "echo hi")).stdout, "hi\n");
  const fnPlain = await runAll(plain, "f() { echo fn-out; }; f");
  assert.match(fnPlain.stdout, /fn-out/);
  const pipePlain = await runAll(plain, "echo m1c-probe | wc -c");
  assert.match(pipePlain.stdout, /10/);
});

test("plain kernel is smaller raw and gzip-9 than the snapshot kernel", { skip }, () => {
  const plainBytes = readFileSync(plainPath);
  const snapBytes = readFileSync(snapPath);
  const plainGz = gzipSync(plainBytes, { level: 9 }).length;
  const snapGz = gzipSync(snapBytes, { level: 9 }).length;
  assert.ok(plainBytes.length < snapBytes.length, `plain raw ${plainBytes.length} must be < snapshot raw ${snapBytes.length}`);
  assert.ok(plainGz < snapGz, `plain gzip ${plainGz} must be < snapshot gzip ${snapGz}`);
});
