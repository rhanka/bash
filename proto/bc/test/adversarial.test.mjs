// The adversarial set of 4.9 on `cur`: no trap, no kernel error on any script input, a clean limit
// result where a limit fires, memory under the configured ceiling, and the engine-level rejections.
// Frozen at the judges tag (7.1).
import assert from "node:assert/strict";
import { test } from "node:test";
import { abiChecks, ASSERTIONS, CEILING, COMMANDS, fixed, MIB, randomInputs, SEED, unsupported } from "../tools/adversarial.mjs";
import { runCase } from "../tools/run.mjs";

/** Runs one input; a thrown value is a trap or a kernel error and fails the assertion. */
async function run(c) {
  try {
    return await runCase({ stage: "C", class: "ok", ...c }, { capture: false });
  } catch (error) {
    assert.fail(`${c.id}: trap or kernel error: ${error?.message ?? JSON.stringify(error)}`);
  }
}

test("the set holds every shape of 4.9 and the committed seed", () => {
  assert.equal(SEED, 20260913);
  const f = fixed();
  for (const id of ["nest-at-limit", "nest-beyond-limit", "word-1mib", "tokens-100k", "unterminated-quote", "unterminated-heredoc", "heredoc-no-delimiter", "nul-script", "nul-stdin", "invalid-utf8-stdin"]) {
    assert.ok(f.some((x) => x.id === id), id);
  }
  assert.equal(f.filter((x) => x.id.startsWith("stdin-16mib")).length, 2 * COMMANDS.length);
  assert.equal(unsupported().length, 40);
  assert.equal(ASSERTIONS.length, 7);
  const random = randomInputs();
  assert.equal(random.length, 10_000);
  assert.equal(new Set(random.map((r) => r.id)).size, 10_000);
  assert.deepEqual(randomInputs(50), random.slice(0, 50));
  // The random byte strings are scripts: they reach the parser of the shell, not the input of one command.
  assert.ok(random.every((r) => r.stdin === undefined && typeof r.script === "string" && r.script !== ""));
  assert.ok(random.some((r) => /[\u0000\u0080-\u00ff]/.test(r.script)), "no random script carries a high or NUL byte");
});

test("no trap and no kernel error on any fixed input, and a limit result is clean", async () => {
  for (const c of fixed()) {
    const r = await run(c);
    assert.ok(Number.isInteger(r.exit), `${c.id}: no integer status`);
    if (r.exit === 126) assert.match(r.err, /limit|exceeded/, `${c.id}: ${JSON.stringify(r.err)}`);
  }
});

test("memory stays under the configured ceiling on the 1 MiB word", async () => {
  const r = await runCase({ stage: "A", class: "ok", script: "echo " + "a".repeat(MIB) }, { capture: false, memory: CEILING });
  assert.deepEqual(Object.keys(r.mem).sort(), ["ceiling", "highWater"]);
  assert.equal(r.mem.ceiling, CEILING);
  assert.ok(r.mem.highWater > 0, "no memory was measured");
  assert.ok(r.mem.highWater <= r.mem.ceiling, `high-water ${r.mem.highWater} over the ceiling ${r.mem.ceiling}`);
});

test("no trap and no kernel error on every unsupported construct and on 10,000 random scripts", async () => {
  for (const c of [...unsupported(), ...randomInputs()]) assert.ok(Number.isInteger((await run(c)).exit), c.id);
});

test("a stale epoch, a reply of the wrong kind and a resume without a request are rejected", async () => {
  const checks = await abiChecks();
  assert.deepEqual(checks.map((c) => c.pass), [true, true, true], JSON.stringify(checks));
  assert.deepEqual(checks.map((c) => c.detail), ["stale-epoch", "bad-state", "bad-state"], JSON.stringify(checks));
});
