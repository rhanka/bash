import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../dist/js/index.js";
import { fixture10k, M4, prepareM4 } from "../bench/m4.mjs";

test("M4 verifies the four L12 snapshots on the release and checks the timing scripts", async () => {
  const input = fixture10k();
  assert.equal(input.length, 328821);
  assert.equal(input.split("\n").length - 1, 10000);
  assert.deepEqual(Object.keys(M4), ["M4_grep", "M4_sed", "M4_awk", "M4_sort"]);
  for (const id of Object.keys(M4)) {
    const { bash, script, stdout } = await prepareM4(Bash, id);
    assert.equal(script.endsWith(" > /dev/null"), ["M4_sed", "M4_sort"].includes(id));
    const r = await bash.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [stdout, "", 0], id);
  }
});

test("silent no-ops cannot satisfy the redirected M4 oracles", async () => {
  class Stub {
    async exec() { return { stdout: "", stderr: "", exitCode: 0 }; }
  }
  for (const id of Object.keys(M4)) await assert.rejects(prepareM4(Stub, id), /oracle mismatch/);
});
