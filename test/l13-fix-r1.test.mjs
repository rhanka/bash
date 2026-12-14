// L13 fix lane 162-r1: the divergences and sandbox rows of test/cases/l13-fix-r1 are asserted here
// against our behaviour, the parity replay asserting the reference snapshots of the strict cases.
import assert from "node:assert/strict";
import { test } from "node:test";
import { bash } from "./kt.mjs";

const NUL = "\u0000";
const FILES = { "/w/f": "a\n", "/w/g": "a\n" };
const sh = (extra) => bash({ files: { ...FILES }, cwd: "/w", ...extra });

async function run(script, expect, extra) {
  const b = sh(extra);
  const r = await b.exec(script);
  assert.equal(r.stdout, expect.out ?? "", `${script}: stdout`);
  assert.equal(r.stderr, expect.err ?? "", `${script}: stderr`);
  assert.equal(r.exitCode, expect.code ?? 0, `${script}: status`);
  for (const [path, want] of Object.entries(expect.files ?? {})) {
    const got = await b.fs.readFileBuffer(path);
    assert.equal(new TextDecoder().decode(got), want, `${script}: ${path}`);
  }
  return b;
}

test("P-L13-14 a NUL in a w name is a prepare error before any edit", async () => {
  const one = `bad${NUL}path`;
  const b = await run(`sed -i.bak -e 's/a/b/' -e 'w ${one}' f; echo $?; cat f`, {
    out: "1\na\n",
    err: `sed: couldn't open file ${one}: No such file or directory\n`,
    files: { "/w/f": "a\n" },
  });
  const bak = await b.exec("test -e f.bak; echo $?");
  assert.equal(bak.stdout, "1\n", "no backup is written before the prepare error");
  await run(`sed -i -e 'w ./bad${NUL}name' f; echo $?; cat f`, {
    out: "1\na\n",
    err: `sed: couldn't open file ./bad${NUL}name: No such file or directory\n`,
    files: { "/w/f": "a\n" },
  });
});

test("P-L13-16 a NUL in an r or R name is unreadable and adds nothing", async () => {
  await run(`sed -e '1r bad${NUL}path' -e '1R ./bad${NUL}name' f; echo $?; cat f`, {
    out: "a\n0\na\n",
    files: { "/w/f": "a\n" },
  });
});

test("P-L13-14 deferred writes follow the first write order, not the first mention", async () => {
  await run(
    "printf 'a\\n' > o; ln -s o alias; sed -ni -e 'r ./alias' -e 'w o' -e 's/a/b/w alias' f; cat o alias",
    { out: "b\nb\n", files: { "/w/o": "b\n" } },
  );
  await run(
    "sed -ni -e 'r ./nodir2/p' -e 'w ./nodir1/q' -e 's/a/b/w ./nodir2/p' g; echo $?",
    { out: "1\n", err: "sed: couldn't write ./nodir1/q: No such file or directory\n" },
  );
});

test("P-L13-14 a final write error names the first spelling", async () => {
  await run("sed -i 'w ./missing/out' f; echo $?; cat f", {
    out: "1\na\n",
    err: "sed: couldn't write ./missing/out: No such file or directory\n",
    files: { "/w/f": "a\n" },
  });
});

test("P-L13-15 a write to a normalized /dev/stdout is a stream", async () => {
  await run("sed -n 'w /dev/./stdout' f", { out: "a\n" });
  await run("sed -n 'w /dev/./stderr' f", { err: "a\n" });
  await run("sed -n 'w /dev/./stdout' f; cat /dev/stdout", { out: "a\n" });
});

test("P-L13-16 a read of /dev/stdout stays on the volume key", async () => {
  await run("sed 'r /dev/stdout' f", { out: "a\n" });
  await run("sed 'r /dev/./stdout' f", { out: "a\n" });
});

test("§5.4 a w record is the pattern space plus the record newline", async () => {
  await run("printf 'a\\n\\n' > h; sed -n 'N;w o' h; cat o", { out: "a\n\n" });
  await run("printf 'a\\nb\\n' > h; sed -n 'N;s/b/c\\\\n/w q' h; cat q", { out: "a\nc\n\n" });
  await run("printf 'ab' > h; sed -n 'w r' h; cat r", { out: "ab\n" });
  await run("printf 'a\\nb\\n' > h; sed -n 'N;W w' h; cat w", { out: "a\n" });
});

test("S-L13-4 file-name table lookups are metered work", async () => {
  const script = Array.from({ length: 32 }, (_, k) => `r a${String(k).padStart(2, "0")}`).join("\n") + "\n";
  const tight = bash({
    files: { "/w/f": "", "/w/script": script },
    cwd: "/w",
    executionLimits: { maxWorkUnits: 64 },
  });
  const r = await tight.exec("sed -f script f");
  assert.equal(r.exitCode, 126, "a 32-name table trips the work limit");
  assert.match(r.stderr, /aggregate work limit exceeded \(64\)/, "the work limit is the one that trips");
  const ok = await tight.exec("sed -n p f; echo $?");
  assert.equal(ok.stdout, "0\n", "a plain script still fits");
  const free = bash({ files: { "/w/f": "", "/w/script": script }, cwd: "/w" });
  const wide = await free.exec("sed -f script f");
  assert.equal(wide.exitCode, 0, "the default profile accepts the same script");
});
