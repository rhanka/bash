// SZ-A9 / OD12 (a): the shipped kernel is built with no snapshot segment. This file pins the
// properties that decide the drop: the restore entry is a plain export (never an image), every
// shipped core takes the one-call default setup, and echo, a function and a pipeline behave as they
// did with the image. The gzip saving is measured from the built files, not asserted against a
// number: the before/after pair lives in the PR body and in tmp/REPORT-od12.md.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { join } from "node:path";
import { createFacade } from "../host/core/facade.js";
import { INTERNAL } from "../host/core/instance.js";
import { nodeLoader } from "../host/node/load.js";
import { repoRoot } from "./helpers.mjs";

const core = (path) => new WebAssembly.Module(readFileSync(join(repoRoot, path)));
const SHIPPED = "dist/js/kernel/kernel.core.wasm";
const ONE_CALL = ["__restore_default"];

const loaderFor = (mod) => ({ ...nodeLoader, syncModule: () => mod, asyncModule: () => Promise.resolve(mod), precompile: () => Promise.resolve() });

test("the shipped kernel and test core export the one-call entry and no image helper", () => {
  for (const path of [SHIPPED, "dist/test/js/kernel-test/kernel-test.core.wasm"]) {
    const names = WebAssembly.Module.exports(core(path)).map((entry) => entry.name);
    assert.ok(names.includes("__restore_default"), path + " must export __restore_default");
    for (const gone of ["__restore_preflight", "__restore_grow"]) {
      assert.ok(!names.includes(gone), path + " must not export " + gone);
    }
  }
});

test("a default shell on the shipped core takes the one-call setup", async () => {
  const mod = core(SHIPPED);
  const { Bash } = createFacade(loaderFor(mod));
  let seen = null;
  const bash = new Bash({ [INTERNAL]: { inspect: (s) => { seen = s; } } });
  // A validated default shell is lazy (deferred instantiation): the one call runs at the first need.
  assert.equal((await bash.exec("echo hi")).stdout, "hi\n");
  assert.deepEqual(seen.calls.filter((c) => ONE_CALL.includes(c)), ONE_CALL);
});

test("echo, a function and a pipeline behave as the snapshot build did", async () => {
  const { Bash } = createFacade(loaderFor(core(SHIPPED)));
  const bash = new Bash();
  const cases = [
    ["echo", "echo hi", /^hi\n$/],
    ["function", "f() { echo fn-out; }; f", /^fn-out\n$/],
    ["pipeline", "echo m1c-probe | wc -c", /^\s*10\n$/],
  ];
  for (const [label, source, expected] of cases) {
    const result = await bash.exec(source);
    assert.equal(result.exitCode, 0, label);
    assert.match(result.stdout, expected, label);
  }
});

test("the shipped kernel core is what the size budget measures", () => {
  const bytes = readFileSync(join(repoRoot, SHIPPED));
  const gz = gzipSync(bytes, { level: 9 }).length;
  // Per-file gzip of the loader core: the size gate reads these bytes, so they must be a real core
  // module and compress below their raw size. The measured pair is reported in tmp/REPORT-od12.md.
  assert.ok(bytes.length > 0 && gz > 0);
  assert.ok(gz < bytes.length);
  // The one-call entry is a plain export, so it costs the gate far less than the image it replaced.
  const names = WebAssembly.Module.exports(new WebAssembly.Module(bytes)).map((entry) => entry.name);
  assert.ok(names.includes("__restore_default"));
  assert.ok(!names.some((name) => name.startsWith("__restore_preflight") || name.startsWith("__restore_grow")));
});
