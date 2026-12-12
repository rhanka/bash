// The adversarial set of 4.9 on `cur`: no trap, no kernel error on any script input, a clean limit
// result where a limit fires, memory under the configured ceiling, and the engine-level rejections.
// Frozen at the judges tag (7.1).
import assert from "node:assert/strict";
import { test } from "node:test";
import { abiChecks, ASSERTIONS, CEILING, COMMANDS, fixed, MIB, randomInputs, rawChecks, SEED, unsupported } from "../tools/adversarial.mjs";
import { runCase } from "../tools/run.mjs";

/** Runs one input under the ceiling of 4.9; a thrown value is a trap or a kernel error and fails. */
async function run(c) {
  let r;
  try {
    r = await runCase({ stage: "C", class: "ok", ...c }, { capture: false, memory: CEILING });
  } catch (error) {
    assert.fail(`${c.id}: trap or kernel error: ${error?.message ?? JSON.stringify(error)}`);
  }
  // Every execution is measured, not one shape of input: a reading of zero means nothing was sampled.
  assert.deepEqual(Object.keys(r.mem).sort(), ["ceiling", "highWater"], c.id);
  assert.equal(r.mem.ceiling, CEILING, c.id);
  assert.ok(r.mem.highWater > 0, `${c.id}: no memory was measured`);
  assert.ok(r.mem.highWater <= r.mem.ceiling, `${c.id}: high-water ${r.mem.highWater} over the ceiling ${r.mem.ceiling}`);
  return r;
}

test("the set holds every shape of 4.9 and the committed seed", () => {
  assert.equal(SEED, 20260913);
  const f = fixed();
  for (const id of ["nest-at-limit", "nest-beyond-limit", "word-1mib", "tokens-100k", "unterminated-quote", "unterminated-heredoc", "heredoc-no-delimiter", "nul-script", "nul-stdin", "invalid-utf8-stdin"]) {
    assert.ok(f.some((x) => x.id === id), id);
  }
  assert.equal(f.filter((x) => x.id.startsWith("stdin-16mib")).length, 2 * COMMANDS.length);
  assert.equal(unsupported().length, 40);
  assert.equal(ASSERTIONS.length, 8);
  const random = randomInputs();
  assert.equal(random.length, 10_000);
  assert.equal(new Set(random.map((r) => r.id)).size, 10_000);
  assert.deepEqual(randomInputs(50), random.slice(0, 50));
  // The random inputs are byte strings: `bytes` is what the parser receives, `script` the same bytes
  // one per character, the form `Bash.exec` takes.
  assert.ok(random.every((r) => r.stdin === undefined && typeof r.script === "string" && r.bytes instanceof Uint8Array));
  assert.ok(random.every((r) => r.bytes.length === r.script.length), "a script does not carry the bytes it names");
  // One-byte inputs are drawn from 256 values, so they repeat; every longer string is distinct.
  const longer = random.filter((r) => r.bytes.length > 1);
  assert.equal(new Set(longer.map((r) => Array.from(r.bytes).join(","))).size, longer.length);
  assert.ok(new Set(random.map((r) => Array.from(r.bytes).join(","))).size >= 9_900, "the strings repeat");
  assert.equal(new Set(random.map((r) => r.bytes.length)).size, 64, "the lengths are not varied");
  const seen = new Set(random.flatMap((r) => Array.from(r.bytes)));
  assert.equal(seen.size, 256, `only ${seen.size} byte values occur`);
  assert.ok(random.some((r) => r.bytes.includes(0)) && random.some((r) => Array.from(r.bytes).some((b) => b >= 0x80)), "no random input carries a NUL or a high byte");
});

test("no trap and no kernel error on any fixed input, and a limit result is clean", async () => {
  for (const c of fixed()) {
    const r = await run(c);
    assert.ok(Number.isInteger(r.exit), `${c.id}: no integer status`);
    if (r.exit === 126) assert.match(r.err, /limit|exceeded/, `${c.id}: ${JSON.stringify(r.err)}`);
  }
});

test("memory stays under the configured ceiling on the 1 MiB word", async () => {
  const r = await run({ id: "word-1mib", script: "echo " + "a".repeat(MIB) });
  assert.equal(r.mem.ceiling, CEILING);
});

test("no trap and no kernel error on every unsupported construct and on 10,000 random scripts", async () => {
  for (const c of [...unsupported(), ...randomInputs()]) assert.ok(Number.isInteger((await run(c)).exit), c.id);
});

test("no trap and no kernel error on the random byte strings through the byte-oriented entry", () => {
  const r = rawChecks(randomInputs());
  assert.deepEqual(r.failed, [], "a raw script trapped or errored in the kernel");
  assert.ok(r.highWater > 0, "no memory was measured");
  assert.ok(r.highWater <= r.ceiling, `high-water ${r.highWater} over the ceiling ${r.ceiling}`);
});

test("a stale epoch, a reply of the wrong kind and a resume without a request are rejected", async () => {
  const checks = await abiChecks();
  assert.deepEqual(checks.map((c) => c.pass), [true, true, true], JSON.stringify(checks));
  assert.deepEqual(checks.map((c) => c.detail), ["stale-epoch", "bad-state", "bad-state"], JSON.stringify(checks));
});
