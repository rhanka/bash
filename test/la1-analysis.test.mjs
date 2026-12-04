import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";
import { INTERNAL } from "../host/core/instance.js";

function inspectShell(options = {}) {
  let seen;
  const bash = new Bash({ ...options, [INTERNAL]: { inspect: (value) => { seen = value; } } });
  return { bash, seen };
}

test("the private analysis slot is bounded, exclusive and reusable", async () => {
  const { bash, seen } = inspectShell();
  const core = seen.exports;
  const clean = core.__snapshot_probe();
  assert.equal(core.__analysis_reserve(16_385), 0);
  const ptr = core.__analysis_reserve(3) >>> 0;
  assert.notEqual(ptr, 0);
  try {
    assert.equal(core.__analysis_reserve(3), 0);
    assert.equal(core.__snapshot_probe() & 1n, 0n);
    new Uint8Array(core.memory.buffer, ptr, 3).set(new TextEncoder().encode("pwd"));
    assert.equal(core.__analyze_sites(ptr + 1, 3, ptr + 3, 65536, 100000, 65536, 1024), -1);
    assert.equal(core.__analyze_sites(ptr, 3, ptr + 2, 65536, 100000, 65536, 1024), -1);
    assert.equal(core.__analyze_sites(ptr, 3, ptr + 3, 65537, 100000, 65536, 1024), -1);
    assert.equal(core.__analyze_sites(ptr, 3, ptr + 3, 65536, 1, 65536, 1024), -1);
    assert.equal(core.__analyze_sites(ptr, 3, ptr + 3, 65536, 100000, 1, 1024), -1);
    assert.equal(core.__analyze_sites(ptr, 3, ptr + 3, 65536, 100000, 65536, 1024), 20);
    assert.deepEqual([...new Uint8Array(core.memory.buffer, ptr + 3, 4)], [0, 1, 1, 0]);
  } finally {
    core.__analysis_release();
  }
  assert.equal(core.__snapshot_probe(), clean);
  assert.equal((await bash.exec("echo ok")).stdout, "ok\n");
});
