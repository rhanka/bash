// L9a-1 gate 4: grep coverage flag table and trigger-site rules (spec §5.7).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";
import { Instance } from "../host/core/instance.js";
import { internal, module } from "./kt.mjs";

const GREP_FLAGS = [
  "-E", "-F", "-P", "-i", "-v", "-w", "-x", "-c", "-l", "-L",
  "-n", "-h", "-o", "-q", "-r", "-m", "-A", "-B", "-C", "-e", "-f",
  "-R", "--recursive", "--include", "--exclude", "--exclude-dir",
];

async function flagHits(script, files = { "/w/a.txt": "foo\nFOO\nbar\n", "/w/p.txt": "foo\n" }) {
  const hits = [];
  const bash = new Bash({
    cwd: "/w",
    files,
    coverage: { hit: (f) => hits.push(f) },
  });
  await bash.exec(script);
  return hits.filter((h) => h.startsWith("cmd:flag:"));
}

test("all 21 grep flag coverage identifiers are registered in order", () => {
  const { engine } = new Instance(module, internal());
  engine.configure(256n << 20n);
  const names = engine.coverageFeatures();
  const grepFlags = names.filter((n) => n.startsWith("cmd:flag:grep:"));
  assert.deepEqual(grepFlags, GREP_FLAGS.map((f) => `cmd:flag:grep:${f}`));
});

test("every S1 grep flag hits as a standalone argument", async () => {
  const checks = [
    ["grep -E 'fo+' a.txt", "-E"],
    ["grep -F foo a.txt", "-F"],
    ["grep -P 'f\\w+' a.txt", "-P"],
    ["grep -i foo a.txt", "-i"],
    ["grep -v foo a.txt", "-v"],
    ["grep -w foo a.txt", "-w"],
    ["grep -x foo a.txt", "-x"],
    ["grep -c foo a.txt", "-c"],
    ["grep -l foo a.txt", "-l"],
    ["grep -L zzz a.txt", "-L"],
    ["grep -n foo a.txt", "-n"],
    ["grep -h foo a.txt", "-h"],
    ["grep -o foo a.txt", "-o"],
    ["grep -q foo a.txt", "-q"],
    ["grep -m 1 foo a.txt", "-m"],
    ["grep -e foo a.txt", "-e"],
    ["grep -f p.txt a.txt", "-f"],
  ];
  for (const [script, flag] of checks) {
    assert.deepEqual(await flagHits(script), [`cmd:flag:grep:${flag}`], script);
  }
});

test("trigger-site rules: order, duplicates, clusters, long, values, errors, functions, egrep/fgrep", async () => {
  assert.deepEqual(await flagHits("grep -i -n foo a.txt"), ["cmd:flag:grep:-i", "cmd:flag:grep:-n"]);
  assert.deepEqual(await flagHits("grep -e foo -e bar -c a.txt"), ["cmd:flag:grep:-e", "cmd:flag:grep:-e", "cmd:flag:grep:-c"]);
  assert.deepEqual(await flagHits("grep -in foo a.txt"), []);
  assert.deepEqual(await flagHits("grep -m1 foo a.txt"), []);
  assert.deepEqual(await flagHits("grep --ignore-case foo a.txt"), []);
  assert.deepEqual(await flagHits("grep -e -v a.txt"), ["cmd:flag:grep:-e", "cmd:flag:grep:-v"]);
  assert.deepEqual(await flagHits("grep -- -v a.txt"), ["cmd:flag:grep:-v"]);
  assert.deepEqual(await flagHits("grep -n foo nope.txt"), ["cmd:flag:grep:-n"]);
  assert.deepEqual(await flagHits("grep -r foo a.txt"), ["cmd:flag:grep:-r"]);
  assert.deepEqual(await flagHits('f() { grep -l "$@"; }; f -i foo a.txt'), ["cmd:flag:grep:-l", "cmd:flag:grep:-i"]);
  assert.deepEqual(await flagHits("egrep -i foo a.txt"), []);
  assert.deepEqual(await flagHits("fgrep -n foo a.txt"), []);
  assert.deepEqual(await flagHits("grep --help"), []);
});
