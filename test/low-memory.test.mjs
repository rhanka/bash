// The `--low-memory-unused` lane gate: [0, 1024) is assumed unused, so prove no depth
// guard path on the shipped kernel ever reaches it. Pre-fill the region with a canary,
// drive nested functions, eval and command substitution until each guard trips with a
// clean bash error (no Wasm trap), and require the canary intact and the shell usable.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createFacade } from "../host/core/facade.js";
import { INTERNAL } from "../host/core/instance.js";
import { nodeLoader } from "../host/node/load.js";
import { repoRoot } from "./helpers.mjs";
import { auditLowMemory } from "../tools/low-memory-audit.mjs";

const prodCore = () => new WebAssembly.Module(readFileSync(join(repoRoot, "dist/js/kernel/kernel.core.wasm")));
const loaderFor = (mod) => ({ ...nodeLoader, syncModule: () => mod,
  asyncModule: () => Promise.resolve(mod), precompile: () => Promise.resolve() });

async function buildShipped() {
  let seen = null;
  const { Bash } = createFacade(loaderFor(prodCore()));
  const bash = new Bash({ [INTERNAL]: { inspect: (s) => { seen = s; } } });
  return { bash, seen: () => seen ?? assert.fail("the store was never linked") };
}

function fillCanary(memory) {
  new Uint8Array(memory.buffer, 0, 1024).fill(0xa5);
}

function canaryIntact(memory) {
  return [...new Uint8Array(memory.buffer, 0, 1024)].every((b) => b === 0xa5);
}

test("the shipped kernel's layout facts match the audit", () => {
  const facts = auditLowMemory(join(repoRoot, "dist/js/kernel/kernel.core.wasm"));
  assert.ok(facts.minOffset >= 1024, "no active segment below 1024");
  assert.equal(facts.stackFirst, true, "the component linker pins stack-first");
  assert.equal(facts.stackBottom, 0, "stack-first bottoms at 0: residual exposure stays flagged");
  assert.ok(facts.maxFrame > 0, "frame scan found prologues");
});

test("deep recursion never reaches [0, 1024): canary intact, guard errors clean", async () => {
  const { bash, seen } = await buildShipped();
  assert.equal((await bash.exec("echo warm")).exitCode, 0);
  const { memory } = seen().exports;
  fillCanary(memory);
  // Nested function calls trip maxCallDepth (100).
  const calls = await bash.exec("f() { f; }; f");
  assert.equal(calls.exitCode, 126);
  assert.match(calls.stderr, /maximum recursion depth \(100\) exceeded/);
  assert.ok(canaryIntact(memory), "call storm clobbered [0, 1024)");
  // Self-referential eval trips maxSourceDepth (100).
  const evals = await bash.exec("x='eval \"$x\"'; eval \"$x\"");
  assert.equal(evals.exitCode, 126);
  assert.match(evals.stderr, /maximum nesting depth \(100\) exceeded/);
  assert.ok(canaryIntact(memory), "eval storm clobbered [0, 1024)");
  // Deeply nested command substitution trips maxSubstitutionDepth (50).
  let subst = "echo x";
  for (let i = 0; i < 105; i++) subst = `echo $(${subst})`;
  const subs = await bash.exec(subst);
  assert.equal(subs.exitCode, 126);
  assert.match(subs.stderr, /Command substitution nesting limit exceeded \(50\)/);
  assert.ok(canaryIntact(memory), "substitution storm clobbered [0, 1024)");
  // Clean errors, not traps: the shell still runs after every guard tripped.
  assert.equal((await bash.exec("echo ok")).exitCode, 0);
  assert.ok(canaryIntact(memory), "recovery clobbered [0, 1024)");
});
