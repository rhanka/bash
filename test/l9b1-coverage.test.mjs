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
    ["env echo -i", 0, ["cmd:flag:env:-i"]],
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
  const r = await new BrowserBash({ coverage: { hit: (f) => hits.push(f) } }).exec("env -i A=1; basename -a -s .c x.c; head -n 1 -q; tail -c 1 -v; wc -l -w -c -m; cut -d , -f 1 -s <<< 'a,b'; cut -c 1 <<< a");
  assert.equal(r.exitCode, 0);
  assert.deepEqual(hits.filter((h) => h.startsWith("cmd:flag:")), []);
  assert.ok(hits.includes("bash:cmd:SimpleCommand"));
});

test("l9b1 S2 coverage: head & tail flags and consequences 1-5", async () => {
  const files = { "/home/user/a.txt": "l1\nl2\nl3\n" };
  for (const [script, wantExit, wantFlags] of [
    ["head -n 1 -q a.txt", 0, ["cmd:flag:head:-n", "cmd:flag:head:-q"]],
    ["head -c 2 -v a.txt", 0, ["cmd:flag:head:-c", "cmd:flag:head:-v"]],
    ["head -n2 --lines=1 -2 a.txt", 0, []],
    ["tail -n 1 -c 2 -q -v a.txt", 0, ["cmd:flag:tail:-n", "cmd:flag:tail:-c", "cmd:flag:tail:-q", "cmd:flag:tail:-v"]],
    ["tail -n 1 -n +2 a.txt", 0, ["cmd:flag:tail:-n", "cmd:flag:tail:-n"]],
    ["head -n 1 --help", 0, ["cmd:flag:head:-n"]],
    ["tail -n abc a.txt", 1, ["cmd:flag:tail:-n"]],
  ]) {
    const { r, flags } = await hitsFor(script, { files, cwd: "/home/user" });
    assert.equal(r.exitCode, wantExit, script);
    assert.deepEqual(flags, wantFlags, script);
  }
  const lim = await hitsFor("head -c 5 a.txt", { files, cwd: "/home/user", executionLimits: { maxOutputSize: 4 } });
  assert.deepEqual([lim.r.exitCode, lim.flags], [126, ["cmd:flag:head:-c"]]);
});

test("l9b1 S3 coverage: wc and cut flags and consequences 1-5", async () => {
  const files = { "/home/user/a": "a,b\n" };
  for (const [script, wantExit, wantFlags] of [
    ["wc -l -w -c -m a", 0, ["cmd:flag:wc:-l", "cmd:flag:wc:-w", "cmd:flag:wc:-c", "cmd:flag:wc:-m"]],
    ["wc -lw a", 0, []],
    ["wc -l -l a", 0, ["cmd:flag:wc:-l", "cmd:flag:wc:-l"]],
    ["wc -- -l a", 1, ["cmd:flag:wc:-l"]],
    ["wc -l --help", 0, ["cmd:flag:wc:-l"]],
    ["cut -d , -f 1 -s a", 0, ["cmd:flag:cut:-d", "cmd:flag:cut:-f", "cmd:flag:cut:-s"]],
    ["cut -c 1 a", 0, ["cmd:flag:cut:-c"]],
    ["cut -d, -f1 a", 0, []],
    ["cut -f", 1, ["cmd:flag:cut:-f"]],
  ]) {
    const { r, flags } = await hitsFor(script, { files, cwd: "/home/user" });
    assert.equal(r.exitCode, wantExit, script);
    assert.deepEqual(flags, wantFlags, script);
  }
  const lim = await hitsFor("cut -c 1-5 a", { files: { "/home/user/a": "123456789\n" }, cwd: "/home/user", executionLimits: { maxOutputSize: 4 } });
  assert.deepEqual([lim.r.exitCode, lim.flags], [126, ["cmd:flag:cut:-c"]]);
});

test("l9b1 S4 coverage: consequence 7 (env COMMAND nested hits)", async () => {
  const c1 = await hitsFor("env -i echo -n hi");
  assert.deepEqual(c1.r.stdout, "hi");
  assert.deepEqual(c1.hits, [
    "bash:cmd:SimpleCommand", "bash:expansion:word_glob", "bash:expansion:word_glob",
    "bash:expansion:word_glob", "bash:expansion:word_glob", "cmd:flag:env:-i",
    "bash:cmd:SimpleCommand", "bash:builtin:command", "bash:builtin:echo", "cmd:flag:echo:-n",
  ]);
  const c2 = await hitsFor("env nosuch");
  assert.equal(c2.r.exitCode, 127);
  assert.deepEqual(c2.hits, [
    "bash:cmd:SimpleCommand", "bash:expansion:word_glob",
    "bash:cmd:SimpleCommand", "bash:builtin:command",
  ]);
  const c3 = await hitsFor("env env echo nested");
  assert.equal(c3.r.stdout, "nested\n");
  assert.deepEqual(c3.hits, [
    "bash:cmd:SimpleCommand", "bash:expansion:word_glob", "bash:expansion:word_glob",
    "bash:expansion:word_glob",
    "bash:cmd:SimpleCommand", "bash:builtin:command",
    "bash:cmd:SimpleCommand", "bash:builtin:command", "bash:builtin:echo",
  ]);
});
