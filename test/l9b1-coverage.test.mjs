// L9b-1 gate 4 (S1): cmd:flag:* coverage hits and consequences 1-6 of spec §5.8.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Bash as BrowserBash } from "../host/browser.js";
import { Bash as NodeBash } from "../host/index.js";

async function hitsFor(script, options = {}) {
  const hits = [];
  const r = await new NodeBash({ ...options, coverage: { hit: (f) => hits.push(f) } }).exec(script);
  return { r, hits, flags: hits.filter((h) => h.startsWith("cmd:flag:")) };
}

test("l9b1 S1 coverage: cases 6, 14 and consequences 1-5", async () => {
  for (const [script, wantExit, wantFlags] of [
    ["env -i -u A A=1", 0, ["cmd:flag:env:-i", "cmd:flag:env:-u"]],
    ["env -i -uA", 0, ["cmd:flag:env:-i"]],
    ["env -i --unset=A", 0, ["cmd:flag:env:-i"]],
    ["env --ignore-environment -i", 0, ["cmd:flag:env:-i"]],
    ["env -i -u -i", 0, ["cmd:flag:env:-i", "cmd:flag:env:-u", "cmd:flag:env:-i"]],
    ["basename -a -s .c a.c", 0, ["cmd:flag:basename:-a", "cmd:flag:basename:-s"]],
    ["basename --multiple --suffix=.c a.c", 0, []],
    ["basename a/b -a", 0, ["cmd:flag:basename:-a"]],
    ["env -i -iu A=1", 0, ["cmd:flag:env:-i"]],
    ["env echo -i", 1, ["cmd:flag:env:-i"]],
    ["basename -as.c a.c", 0, []],
    ["basename -a -s .c -a x.c", 0, ["cmd:flag:basename:-a", "cmd:flag:basename:-s", "cmd:flag:basename:-a"]],
    ["env -i --help", 0, ["cmd:flag:env:-i"]],
    ["env -i --bogus", 1, ["cmd:flag:env:-i"]],
  ]) {
    const { r, flags } = await hitsFor(script);
    assert.equal(r.exitCode, wantExit, script);
    assert.deepEqual(flags, wantFlags, script);
  }
  const lim = await hitsFor("env -i A=0123456789012345678901234567890", { executionLimits: { maxOutputSize: 30 } });
  assert.deepEqual([lim.r.exitCode, lim.flags], [126, ["cmd:flag:env:-i"]]);

  const seq = await hitsFor("basename -a x");
  assert.deepEqual(seq.hits, [
    "bash:cmd:SimpleCommand", "bash:expansion:word_glob", "bash:expansion:word_glob",
    "cmd:flag:basename:-a",
  ]);
});

test("l9b1 S1 coverage: consequence 6 (browser entry filters cmd:flag:*)", async () => {
  await BrowserBash.precompile(readFileSync(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url)));
  const hits = [];
  const r = await new BrowserBash({ coverage: { hit: (f) => hits.push(f) } }).exec("env -i A=1; basename -a -s .c x.c");
  assert.equal(r.exitCode, 0);
  assert.deepEqual(hits.filter((h) => h.startsWith("cmd:flag:")), []);
  assert.ok(hits.includes("bash:cmd:SimpleCommand"));
});
