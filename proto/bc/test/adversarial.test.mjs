// The adversarial set of 4.9 on `cur`: no trap, no kernel error on any script input, a clean limit
// result where a limit fires, and the engine-level rejections. Frozen at the judges tag (7.1).
import assert from "node:assert/strict";
import { test } from "node:test";
import { abiChecks, ASSERTIONS, COMMANDS, fixed, randomInputs, SEED, unsupported } from "../tools/adversarial.mjs";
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
  assert.equal(ASSERTIONS.length, 6);
  const random = randomInputs();
  assert.equal(random.length, 10_000);
  assert.equal(new Set(random.map((r) => r.id)).size, 10_000);
  assert.deepEqual(randomInputs(50), random.slice(0, 50));
});

test("no trap and no kernel error on any fixed input, and a limit result is clean", async () => {
  for (const c of fixed()) {
    const r = await run(c);
    assert.ok(Number.isInteger(r.exit), `${c.id}: no integer status`);
    if (r.exit === 126) assert.match(r.err, /limit|exceeded/, `${c.id}: ${JSON.stringify(r.err)}`);
  }
});

test("no trap and no kernel error on every unsupported construct and on 10,000 random byte strings", async () => {
  for (const c of [...unsupported(), ...randomInputs()]) assert.ok(Number.isInteger((await run(c)).exit), c.id);
});

test("a stale epoch, a reply of the wrong kind and a resume without a request are rejected", async () => {
  const checks = await abiChecks();
  assert.deepEqual(checks.map((c) => c.pass), [true, true, true], JSON.stringify(checks));
  assert.equal(checks[0].detail, "stale-epoch");
});
