// L9a-1 gate 10: seeded fuzz slice for grep, egrep and fgrep (>= 2 000 iterations, < 3 s).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";

function rng(seed) {
  let s = seed >>> 0;
  return () => {
    s ^= s << 13;
    s ^= s >>> 17;
    s ^= s << 5;
    return s >>> 0;
  };
}

const CMDS = ["grep", "egrep", "fgrep"];
const FLAGS = [
  "-i", "-v", "-w", "-x", "-c", "-l", "-L", "-n", "-h", "-o", "-q", "-E", "-F", "-P",
  "-in", "-vc", "-m1", "-m0", "-m-1", "-mx", "-z", "--bogus", "--ignore-case", "--count",
  "--max-count=2", "--max-count=x", "--", "-e", "-f",
];
const PATS = [
  "", "a", "foo", "^a", "b$", "a*", "a+", "(a|b)", "[a-z]", "[a", "\\(a", "a{2,1}",
  "a{1001}", "\\1", "é", "-v", "a\nb", ".*", "q*", "a.c", "\\w+",
];
const INPUTS = [
  "", "\n", "foo\nbar\n", "a\r\nb\r\n", "abbc\nxyz", "É\né\nété né\n",
  "x\0y\nz\n", "\xffa\n\xfeb\n", "a ".repeat(40) + "\n",
];

function sq(s) {
  return "'" + s.replace(/'/g, "'\\''") + "'";
}

test("l9a1 S1 seeded fuzz: 2 000 random grep/egrep/fgrep runs, 0 traps, < 3 s", async () => {
  const next = rng(0x9a151001);
  const pick = (a) => a[next() % a.length];
  const bash = new Bash({
    cwd: "/w",
    files: {
      "/w/a": "foo\nFOO\nbar\n",
      "/w/p": "foo\nbar\n",
      "/w/e": "",
      "/w/b": Buffer.from([0xff, 0x61, 0x0a, 0xfe, 0x62, 0x0a]),
    },
    executionLimits: { maxArrayElements: 64, maxLoopIterations: 64, maxOutputSize: 4096 },
  });
  const t0 = performance.now();
  for (let i = 0; i < 2000; i++) {
    const cmd = pick(CMDS);
    const parts = [cmd];
    const nFlags = next() % 4;
    for (let k = 0; k < nFlags; k++) {
      const f = pick(FLAGS);
      parts.push(f);
      if (f === "-e") parts.push(sq(pick(PATS)));
      else if (f === "-f") parts.push(pick(["p", "e", "nope", "''", "-"]));
    }
    if (next() % 5 !== 0) parts.push(sq(pick(PATS)));
    const fileMode = next() % 4;
    if (fileMode === 1) parts.push("a");
    else if (fileMode === 2) parts.push("a", "b");
    else if (fileMode === 3) parts.push("-", "nope");
    const r = bash.execSync(parts.join(" "), { stdin: pick(INPUTS), stdinKind: "bytes" });
    assert.ok([0, 1, 2, 126].includes(r.exitCode), `iter ${i}: ${parts.join(" ")} -> ${r.exitCode}`);
  }
  const ms = performance.now() - t0;
  console.log(`# l9a1-s1 fuzz: 2000 runs in ${ms.toFixed(1)} ms`);
  assert.ok(ms < 3000, `fuzz took ${ms.toFixed(1)} ms > 3000 ms`);
});
