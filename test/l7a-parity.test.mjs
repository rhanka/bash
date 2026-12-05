// L7a oracle replay (spec/lots/L7a.md sections 6.2 and 7). Every case runs on the public API (InMemoryFs,
// MountableFs and Bash); the in-memory cases that need no host feature also run on a bare kernel volume
// through `vfs.op`. Strict cases compare `expected`; the V15 cases compare `modelB`.
import { test } from "node:test";
import assert from "node:assert/strict";
import * as api from "../host/index.js";
import { Instance } from "../host/core/instance.js";
import { expectedOf, kernelFs, loadCases, publicTarget, runCase } from "../harness/parity/l7a-adapter.mjs";
import { internal, module } from "./kt.mjs";

const cases = loadCases();

/** In-memory cases whose behaviour is host code (encodings, `maxTotalBytes`): public target only. */
const HOST_ONLY = new Set(["001-encodings-roundtrip", "010-hardlink-identity-and-quota", "017-quota-max-total-bytes"]);

function compare(c, got) {
  const want = expectedOf(c);
  for (const [i, step] of want.steps.entries()) assert.deepEqual(got.steps[i], step, `step ${i}: ${JSON.stringify(c.ops[i])}`);
  assert.deepEqual(got.allPaths, want.allPaths);
}

test("the oracle holds 29 cases: 26 strict and 3 V15 divergences with a Model B record", () => {
  assert.equal(cases.length, 29);
  const v15 = cases.filter((c) => c.divergence === "V15");
  assert.deepEqual(v15.map((c) => c.id), ["027-div-symlink-write", "028-div-symlink-append", "029-div-symlink-chmod"]);
  for (const c of v15) assert.ok(c.modelB && c.expected);
});

for (const c of cases) {
  test(`l7a ${c.id} (${c.divergence ?? "strict"}) on the public API`, async () => {
    compare(c, await runCase(c, publicTarget(api, c)));
  });
}

for (const c of cases.filter((c) => c.kind === "in-memory" && !HOST_ONLY.has(c.id))) {
  test(`l7a ${c.id} (${c.divergence ?? "strict"}) on a kernel volume`, async () => {
    const { engine } = new Instance(module, internal());
    engine.configure(64n << 20n);
    compare(c, await runCase(c, await kernelFs(engine, c.init)));
  });
}

test("the kernel volume replays 18 cases: 15 strict and the 3 V15 records", () => {
  const kernel = cases.filter((c) => c.kind === "in-memory" && !HOST_ONLY.has(c.id));
  assert.equal(kernel.length, 18);
  assert.equal(kernel.filter((c) => !c.divergence).length, 15);
});
