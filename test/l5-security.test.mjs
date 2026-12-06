// L5 gate 6, slice L5-1 parts: prototype-like names in functions, locals and namerefs (S10), and a
// growing cell stack stopping at maxLiveBytes (S4).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";
import { repoRoot } from "./helpers.mjs";
import { walk } from "../tools/lib.mjs";

test("L5 gate 6: fiber.rs forbids unsafe_code and non-exempt kernel files contain zero unsafe", () => {
  assert.match(readFileSync(join(repoRoot, "kernel", "src", "fiber.rs"), "utf8"), /^#!\[forbid\(unsafe_code\)\]/m);
  const root = join(repoRoot, "kernel", "src");
  for (const f of walk(root, (p) => p.endsWith(".rs"))) {
    const rel = relative(root, f);
    if (rel.startsWith("mem/") || rel.startsWith("glue/") || rel.startsWith("bindings/")) continue;
    readFileSync(f, "utf8").split("\n").forEach((line, i) => {
      if (!/^\s*\/\//.test(line)) assert.doesNotMatch(line, /\bunsafe\b/, `${rel}:${i + 1}`);
    });
  }
});

test("S10: __proto__, constructor and toString are ordinary function, local and nameref names", async () => {
  const script = '__proto__() { local constructor=c; declare -n toString=constructor; echo "$toString:${FUNCNAME[0]}"; }; __proto__; ' +
    "toString() { echo t; }; toString; constructor=1; declare -n hasOwnProperty=constructor; hasOwnProperty=2; echo $constructor";
  const r = await new Bash().exec(script);
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["c:__proto__\nt\n2\n", "", 0]);
  assert.equal(Object.getPrototypeOf(r.env), null);
  assert.equal(r.env.constructor, "2");
});

test("S4: a cell stack growing in micro stops at maxLiveBytes and the shell stays usable", async () => {
  const limits = { maxWorkUnits: 1e9, maxLoopIterations: 1e9, maxCommandCount: 1e9 };
  const bash = new Bash({ executionLimitProfile: "micro", executionLimits: limits });
  const r = await bash.exec("x=$(printf '%0256d' 0); f() { for ((i=0;;i++)); do local v$i=$x$i; done; }; f");
  assert.equal(r.exitCode, 126, r.stderr);
  assert.match(r.stderr, /live byte limit exceeded/);
  assert.equal((await bash.exec("f() { local a=ok; echo $a; }; f")).stdout, "ok\n");
});
