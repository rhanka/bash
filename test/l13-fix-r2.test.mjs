// L13 fix lane 162-r2: the mixed read/write stream cases of test/cases/l13-fix-r2 are asserted here
// against our behaviour, the parity replay asserting the reference snapshots of the strict cases.
import assert from "node:assert/strict";
import { test } from "node:test";
import { bash } from "./kt.mjs";

const EXTRA = "extra\n";

/** A shell at `/w` whose `/dev` entries hold bytes: `Shell::create` lays them out empty. */
async function shell(files) {
  const b = bash({ files: { "/w/f": "a\n", "/w/g": "a\n", ...files }, cwd: "/w" });
  await b.fs.writeFile("/dev/stdout", EXTRA);
  await b.fs.writeFile("/dev/stderr", EXTRA);
  return b;
}

async function run(b, script, expect) {
  const r = await b.exec(script);
  assert.equal(r.stdout, expect.out ?? "", `${script}: stdout`);
  assert.equal(r.stderr, expect.err ?? "", `${script}: stderr`);
  assert.equal(r.exitCode, expect.code ?? 0, `${script}: status`);
  for (const [path, want] of Object.entries(expect.files ?? {})) {
    assert.equal(new TextDecoder().decode(await b.fs.readFileBuffer(path)), want, `${script}: ${path}`);
  }
  return r;
}

test("§5.5 a read and a write of one spelling keep separate keys", async () => {
  const b = await shell();
  for (const script of [
    "sed -e 'r /dev/stdout' -e 'w /dev/stdout' f",
    "sed -e 'r /dev/./stdout' -e 'w /dev/stdout' f",
    "sed -e 'r /dev/./stdout' -e 'w /dev/./stdout' f",
    "sed -e 'w /dev/stdout' -e 'r /dev/stdout' f",
    "sed -i -e 'r /dev/stdout' -e 'w /dev/stdout' f; cat f",
  ]) await run(b, script, { out: "a\na\nextra\n" });
  // The write reaches the stream, so nothing truncated or finalized the volume entry.
  await run(b, "cat /dev/stdout", { out: EXTRA });
});

test("§5.5 an R source and a W destination of one /dev/stderr spelling stay apart", async () => {
  const b = await shell();
  await run(b, "sed -n -e 's/a/b/w /dev/stderr' -e 'R /dev/stderr' f; cat /dev/stderr", {
    out: "extra\nextra\n",
    err: "b\n",
  });
  await run(b, "sed -e 'r /dev/stderr' -e 'W /dev/stderr' f; cat /dev/stderr", {
    out: "a\nextra\nextra\n",
    err: "a\n",
  });
});

test("§5.5 the single-direction stream shortcuts are unchanged", async () => {
  const b = await shell();
  await run(b, "sed -n 'w /dev/stdout' f; cat /dev/stdout", { out: `a\n${EXTRA}` });
  await run(b, "sed -n 'w /dev/stderr' f; cat /dev/stderr", { out: EXTRA, err: "a\n" });
  await run(b, "sed 'r /dev/stdout' f", { out: `a\n${EXTRA}` });
});

test("§5.5 both spellings of one source still share one R cursor", async () => {
  const b = await shell({ "/dev/stdout": EXTRA });
  await b.fs.writeFile("/dev/stdout", "e1\ne2\n");
  await run(b, "sed -n -e 'R /dev/stdout' -e 'R /dev/./stdout' f", { out: "e1\ne2\n" });
});
