// L13 S2: the divergences recorded in test/parity/exclusions.json are asserted here against our
// behaviour, the parity replay asserting the reference snapshots of the strict cases.
import assert from "node:assert/strict";
import { test } from "node:test";
import { bash } from "./kt.mjs";

const LONG = "0123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789";
const FILES = {
  "/w/a.txt": "one\ntwo\nthree\n",
  "/w/b.txt": "x\ny\n",
  "/w/long.txt": `${LONG}\n`,
  "/w/u.txt": "é\n",
};
const sh = (limits) =>
  bash({ executionLimitProfile: "normal", executionLimits: limits, files: FILES, cwd: "/w" });

async function run(script, expect, limits) {
  const r = await sh(limits).exec(script);
  assert.equal(r.stdout, expect.out ?? "", `${script}: stdout`);
  assert.equal(r.stderr, expect.err ?? "", `${script}: stderr`);
  assert.equal(r.exitCode, expect.code ?? 0, `${script}: status`);
}

test("P-L13-5 t is taken only after a replacement", async () => {
  await run("echo abc | sed 's/b//2;t;s/$/no/'", { out: "abcno\n" });
  await run("echo abcb | sed 's/b//2;t;s/$/no/'", { out: "abc\n" });
  await run("echo abc | sed 's/b/x/'", { out: "axc\n" });
});

test("P-L13-6 c on a range writes its text once, at the range end", async () => {
  await run("sed '1,2c CC' a.txt", { out: "CC\nthree\n" });
  await run("sed '2,3{c X\n}' a.txt", { out: "one\nX\nX\n" });
  await run("sed '1,2!c CC' a.txt", { out: "one\ntwo\nCC\n" });
  await run("sed '2c\\\nCC' a.txt", { out: "one\nCC\nthree\n" });
  await run("printf 'a\\nb\\nc\\n' | sed '2c X\ns/^/y/'", { out: "ya\nX\nyc\n" });
});

test("P-L13-7 n and N flush queued text before the read", async () => {
  await run("printf 'a\\nb\\nc\\n' | sed 'a A\nn;i I'", { out: "a\nA\nI\nb\nc\nA\n" });
  await run("sed '1a A\nN' a.txt", { out: "A\none\ntwo\nthree\n" });
  await run("sed -e 'a A' -e d b.txt", { out: "A\nA\n" });
  await run("sed -e 'a A' -e q b.txt", { out: "x\nA\n" });
  await run("sed -e 'a A' -e Q b.txt", { out: "A\n" });
  await run("printf 'a\\nb' | sed 'a x'", { out: "a\nx\nb\nx\n" });
});

test("P-L13-8 a doubled backslash in a i c text is one backslash", async () => {
  await run("sed 'a a\\\\b' b.txt", { out: "x\na\\b\ny\na\\b\n" });
  await run("sed '1i\\\nq\\\\r' a.txt", { out: "q\\r\none\ntwo\nthree\n" });
});

test("P-L13-18 l writes \\n, octal bytes and folds its lines", async () => {
  await run("printf 'a\\tb\\001\\177\\\\\\n' | sed -n l", { out: "a\\tb\\001\\177\\\\$\n" });
  await run("printf 'a\\nb\\n' | sed -n 'N;l'", { out: "a\\nb$\n" });
  await run("sed -n l long.txt", { out: `${LONG.slice(0, 69)}\\\n${LONG.slice(69)}$\n` });
  await run("sed -n l u.txt", { out: "\\303\\251$\n" });
});

test("P-L13-5/§5.4: i writes its text now, a queues it", async () => {
  await run("sed -e 'i I' -e = -e q a.txt", { out: "I\n1\none\n" });
  await run("sed -e 'H;g;i I' -e 'a A' -e '1c C' -e 'y/a/b/;=;l;z' a.txt", {
    out: "I\nC\nA\nI\n2\none\\ntwo$\n\nA\nI\n3\none\\ntwo\\nthree$\n\nA\n",
  });
});

test("S-L13-3 a restart without input progress keeps the iteration count", async () => {
  await run("printf 'a\\nb\\nc\\nd\\n' | sed -n 'N;$!{P;D};p'", { out: "a\nb\nc\nd\n" }, { maxSedIterations: 4 });
  await run("printf 'a\\n' | sed -n '1h;G;D'", {
    err: "sed: sed: command execution exceeded maximum iterations (4)\n",
    code: 126,
  }, { maxSedIterations: 4 });
  // A restart after a read does reset the counter, and the bound is the profile's by default.
  await run("printf 'a\\nb\\n' | sed -n '1h;G;D'", {
    err: "sed: sed: command execution exceeded maximum iterations (4)\n",
    code: 126,
  }, { maxSedIterations: 4 });
  await run("sed ':a;ba' a.txt", {
    err: "sed: sed: command execution exceeded maximum iterations (100)\n",
    code: 126,
  }, { maxSedIterations: 100 });
});
