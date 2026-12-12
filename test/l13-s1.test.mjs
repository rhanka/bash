// L13 S1: the divergences recorded in test/parity/exclusions.json and the stdin rules of §5.1 are
// asserted here against our behaviour, the parity replay asserting the reference snapshots.
import assert from "node:assert/strict";
import { test } from "node:test";
import { bash } from "./kt.mjs";

const FILES = { "/w/a.txt": "one\ntwo\nthree\n", "/w/b.txt": "x\ny\n" };
const sh = () => bash({ executionLimitProfile: "normal", files: FILES, cwd: "/w" });

async function run(script, expect) {
  const r = await sh().exec(script);
  assert.equal(r.stdout, expect.out ?? "", `${script}: stdout`);
  assert.equal(r.stderr, expect.err ?? "", `${script}: stderr`);
  assert.equal(r.exitCode, expect.code ?? 0, `${script}: status`);
}

test("P-L13-1 address regexes follow the s dialect", async () => {
  await run("sed -E -n '/o\\|w/p' a.txt", {});
  await run("sed -E -n '/(o)/p' a.txt", { out: "one\ntwo\n" });
});

test("P-L13-2 an invalid regex is a diagnostic, status 1", async () => {
  await run("sed -E -n '/(/p' a.txt", { err: "sed: invalid regular expression: (\n", code: 1 });
  await run("sed -n '/[z-a]/p' a.txt", { err: "sed: invalid regular expression: [z-a]\n", code: 1 });
  await run("echo abc | sed 's/\\(a/x/'; echo $?", { out: "1\n", err: "sed: invalid regular expression: \\(a\n" });
});

test("P-L13-3 POSIX BRE backreferences work", async () => {
  await run("echo aab | sed 's/\\(a\\)\\1/x/'", { out: "xb\n" });
});

test("P-L13-4 s///Ng replaces from the Nth match on", async () => {
  await run("echo ooooo | sed 's/o/0/2g'", { out: "o0000\n" });
});

test("P-L13-13 a range end regex is first eligible on the next line", async () => {
  await run("sed -n '1,/one/p' a.txt", { out: "one\ntwo\nthree\n" });
  await run("sed -n '/two/,/two/p' a.txt", { out: "two\nthree\n" });
  await run("sed -n '2,/o/p' a.txt", { out: "two\nthree\n" });
});

test("P-L13-17 #n as the first line of a -f script turns -n on", async () => {
  await run("printf '#n\\np\\n' > f; sed -f f a.txt", { out: "one\ntwo\nthree\n" });
});

test("a doubled backslash in a replacement is one backslash before the escapes expand", async () => {
  await run("echo abc | sed 's/b/x\\ny\\tz\\\\w/'", { out: "ax\ny\tzwc\n" });
});

test("stdin: `-` is always an operand, and a script without files reads stdin", async () => {
  await run("echo hi | sed p", { out: "hi\nhi\n" });
  await run("echo hi | sed p - a.txt", { out: "hi\nhi\none\none\ntwo\ntwo\nthree\nthree\n" });
  await run("sed -n '$p' - < a.txt", { out: "three\n" });
  // Our second `-` replays the (cached) stdin, the reference reads it once: see tmp/REPORT.md.
  await run("sed p - - < a.txt", { out: "one\none\ntwo\ntwo\nthree\nthree\n".repeat(2) });
  // `-` is not a script: `a.txt` is one, and the `a` command is S2.
  await run("sed - a.txt", { err: "sed: invalid command: a\n", code: 1 });
});
