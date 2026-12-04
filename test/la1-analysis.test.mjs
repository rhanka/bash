import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";
import { INTERNAL } from "../host/core/instance.js";
import { linkEngine } from "../host/core/abi/binding.js";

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

test("the binding releases the slot on malformed lifts", () => {
  const good = new Uint8Array([0, 1, 1, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 2, 0, 0xc3, 0xa9]);
  const variants = [
    good.slice(0, -1), new Uint8Array([...good, 0]),
    ...[[0, 4], [1, 2], [2, 129], [4, 1], [8, 3], [12, 4], [13, 64], [17, 0xff]].map(([i, v]) => {
      const bad = good.slice();
      bad[i] = v;
      return bad;
    }),
  ];
  for (const wire of variants) {
    const memory = new WebAssembly.Memory({ initial: 2 });
    const events = [];
    const { _util } = linkEngine(() => ({
      memory,
      __analysis_reserve: () => 16,
      __analyze_sites(_ptr, _len, output) {
        memory.grow(1);
        new Uint8Array(memory.buffer, output, wire.length).set(wire);
        return wire.length;
      },
      __analysis_release() { events.push("release"); },
    }), { onTrap: () => events.push("trap") }, []);
    assert.throws(() => _util.analyzeSites(Uint8Array.of(0xc3, 0xa9), 1000, 1000, 1000),
      WebAssembly.RuntimeError);
    assert.deepEqual(events, ["release", "trap"]);
  }
});
