// L7a oracle replay (spec/lots/L7a.md sections 6.2 and 7), part 1: the in-memory cases run on a kernel
// volume through `vfs.op`. Strict cases compare `expected`; the V15 cases compare `modelB`. Cases that need
// the host part (encodings, `maxTotalBytes`, MountableFs, Bash) stay pending until it lands.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Instance } from "../host/core/instance.js";
import { expectedOf, kernelFs, loadCases, runCase } from "../harness/parity/l7a-adapter.mjs";
import { internal, module } from "./kt.mjs";

const cases = loadCases();

/** Cases whose behaviour lives in host code that part 2 brings, with the missing piece. */
const HOST_PART = new Map([
  ["001-encodings-roundtrip", "BufferEncoding modes are host code (spec 5.3)"],
  ["010-hardlink-identity-and-quota", "maxTotalBytes has no kernel channel in the frozen WIT (spec 5.2.2)"],
  ["017-quota-max-total-bytes", "maxTotalBytes validation is host code (spec 5.2.2)"],
]);

test("the oracle holds 29 cases: 26 strict and 3 V15 divergences with a Model B record", () => {
  assert.equal(cases.length, 29);
  const v15 = cases.filter((c) => c.divergence === "V15");
  assert.deepEqual(v15.map((c) => c.id), ["027-div-symlink-write", "028-div-symlink-append", "029-div-symlink-chmod"]);
  for (const c of v15) assert.ok(c.modelB && c.expected);
});

for (const c of cases) {
  const pending = c.kind !== "in-memory" ? `${c.kind} cases run on the public facade (host part)` : HOST_PART.get(c.id);
  test(`l7a ${c.id} (${c.divergence ?? "strict"})`, { todo: pending }, async () => {
    const { engine } = new Instance(module, internal());
    engine.configure(64n << 20n);
    const got = await runCase(c, await kernelFs(engine, c.init));
    const want = expectedOf(c);
    for (const [i, step] of want.steps.entries()) assert.deepEqual(got.steps[i], step, `step ${i}: ${JSON.stringify(c.ops[i])}`);
    assert.deepEqual(got.allPaths, want.allPaths);
  });
}

test("part 1 replays 18 cases on the kernel volume: 15 strict and the 3 V15 records", () => {
  const kernel = cases.filter((c) => c.kind === "in-memory" && !HOST_PART.has(c.id));
  assert.equal(kernel.length, 18);
  assert.equal(kernel.filter((c) => !c.divergence).length, 15);
});
