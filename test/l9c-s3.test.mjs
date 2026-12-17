import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { Bash, InMemoryFs, ReadWriteFs } from "../host/index.js";
import { INTERNAL } from "./kt.mjs";

test("suffix capacity is inclusive and exhaustion makes no changes", async () => {
  for (const [opts, n, first, last] of [["-d", 10, "0", "9"], ["", 26, "a", "z"]]) {
    for (const [size, unit] of [["-b1", "x"], ["-l1", "text\n"]]) {
      const b = new Bash({ cwd: "/" });
      const script = `split -a1 ${opts} ${size} - p`;
      const fail = await b.exec(script, { stdin: unit.repeat(n) + "!" });
      assert.deepEqual([fail.exitCode, fail.stdout, fail.stderr],
        [1, "", `split: output file suffixes exhausted at ${n} files\n`]);
      assert.equal(await b.fs.exists("/p" + first), false);
      const ok = await b.exec(script, { stdin: unit.repeat(n) });
      assert.equal(ok.exitCode, 0, ok.stderr);
      assert.equal(await b.fs.readFile("/p" + last), unit);
    }
  }
});

test("suffix carry leaves prefix and extension intact, including across a lazy read", async () => {
  let calls = 0;
  const data = Buffer.from(Array.from({ length: 27 }, (_, i) => 255 - i));
  const b = new Bash({ cwd: "/", files: { "/input": async () => { calls++; return data; } } });
  const r = await b.exec("split input sub/p -b1 --additional-suffix=.dat");
  assert.deepEqual([r.exitCode, r.stdout, r.stderr, calls], [0, "", "", 1]);
  for (const [suffix, i] of [["aa", 0], ["az", 25], ["ba", 26]]) {
    const path = "/sub/p" + suffix + ".dat";
    assert.deepEqual([...await b.fs.readFileBuffer(path)], [data[i]]);
    assert.equal((await b.fs.stat(path)).mode, 0o644);
  }
});

test("input and file name caps apply at the boundary before creating output", async () => {
  const limits = { maxStringLength: 100, maxInputBytes: 512 };
  const b = new Bash({ cwd: "/", executionLimits: limits,
    files: { "/at": "a".repeat(512), "/over": "b".repeat(513) } });
  const ok = await b.exec("split -a98 at /p");
  assert.equal(ok.exitCode, 0, ok.stderr);
  assert.equal((await b.fs.stat("/p" + "a".repeat(98))).size, 512);
  for (const [script, reason] of [["split over q", "aggregate input size"],
    ["split -a100 at q", "file name"], ["split -a1000000 at q", "file name"]]) {
    const r = await b.exec(script);
    assert.equal(r.exitCode, 126, r.stderr);
    assert.ok(r.stderr.includes(reason), r.stderr);
  }
  assert.equal(b.fs.getAllPaths().some(p => p.startsWith("/q")), false);
});

test("binary unit suffixes and last size option determine the cut", async () => {
  const b = new Bash({ cwd: "/", files: { "/f": "x".repeat(1024) + "y" } });
  const r = await b.exec("split -n1 -b1kB f");
  assert.equal(r.exitCode, 0, r.stderr);
  assert.equal(await b.fs.readFile("/xab"), "y");
  for (const arg of ["-l0", "-n 0", "-b 2.5", "-a -1", "-l", "-b 1KiB"]) {
    assert.equal((await b.exec("split " + arg)).exitCode, 1, arg);
  }
});

test("the first failed write stops split after truncating completed pieces", async (t) => {
  const root = mkdtempSync("tmp/split-");
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(root + "/pab");
  writeFileSync(root + "/paa", "longer");
  const b = new Bash({ cwd: "/", fs: new ReadWriteFs({ root }) });
  const r = await b.exec("split -b1 - p", { stdin: "abc" });
  assert.equal(r.exitCode, 1);
  assert.match(r.stderr, /pab/);
  assert.equal(await b.fs.readFile("/paa"), "a");
  assert.equal((await b.fs.stat("/pab")).isDirectory, true);
  assert.equal(await b.fs.exists("/pac"), false);
});

test("host reads and writes resume exactly once per piece under tiny fuel", async () => {
  const fs = new InMemoryFs({ "/f": "A".repeat(700) + "\nB\nC" });
  const batches = [];
  const b = new Bash({ fs, cwd: "/", [INTERNAL]: {
    onHostCall(req) {
      if (req.tag === "fs-batch") batches.push(req.val.ops[0].tag);
    },
    onEngine({ Fiber }) {
      const run = Fiber.prototype.run;
      Fiber.prototype.run = function () { return run.call(this, 1n); };
    },
  } });
  const result = await b.exec("split -l1 f");
  assert.equal(result.exitCode, 0, result.stderr);
  assert.deepEqual(batches.filter(tag => tag !== "stat"), ["read-file", "write-file", "write-file", "write-file"]);
  assert.equal(await fs.readFile("/xaa"), "A".repeat(700) + "\n");
  assert.equal(await fs.readFile("/xab"), "B\n");
  assert.equal(await fs.readFile("/xac"), "C");
});

test("work and live byte limits stop suffix construction before writes", async () => {
  for (const [executionLimits, message] of [
    [{ maxLiveBytes: 120000 }, "live byte limit"],
    [{ maxWorkUnits: 100 }, "aggregate work limit"],
  ]) {
    const b = new Bash({ cwd: "/", executionLimits });
    const r = await b.exec("split -a200000", { stdin: "x" });
    assert.equal(r.exitCode, 126);
    assert.ok(r.stderr.includes(message), r.stderr);
    assert.equal(b.fs.getAllPaths().some(p => p.startsWith("/x")), false);
  }
});

test("long suffixes resume with their extension and saturate the piece count", async () => {
  const b = new Bash({ cwd: "/", [INTERNAL]: {
    onEngine({ Fiber }) {
      const run = Fiber.prototype.run;
      Fiber.prototype.run = function () { return run.call(this, 1n); };
    },
  } });
  const r = await b.exec("split -a1025 -b1 --additional-suffix=.end", { stdin: "xy" });
  assert.equal(r.exitCode, 0, r.stderr);
  assert.equal(await b.fs.readFile("/x" + "a".repeat(1024) + "b.end"), "y");
});

test("a host write must fit at least one data byte alongside its path", async () => {
  const fs = new InMemoryFs();
  const b = new Bash({ fs, cwd: "/" });
  const r = await b.exec("split -a1000000 --additional-suffix=" + "z".repeat(48502), { stdin: "x" });
  assert.equal(r.exitCode, 1);
  assert.ok(r.stderr.endsWith("File too large\n"));
  assert.equal(fs.getAllPaths().some(p => p.startsWith("/x")), false);
});

test("piece limit precedes suffix exhaustion and preserves existing files", async () => {
  const b = new Bash({ cwd: "/", files: { "/partaa": "keep" }, [INTERNAL]: {
    onEngine({ Fiber }) {
      const run = Fiber.prototype.run;
      Fiber.prototype.run = function () { return run.call(this, 1n); };
    },
  } });
  for (const [opts, stdin, pieces] of [
    ["-b1", "x".repeat(100000), 100000],
    ["-b1", "x".repeat(100001), 100001],
    ["-b2 -a4", "x".repeat(200005), 100003],
    ["-l1", "\n".repeat(100000), 100000],
    ["-l1", "\n".repeat(100000) + "x", 100001],
    ["-l2", "a\n".repeat(200001), 100001],
    ["-l2 -a4", "\n".repeat(200004), 100002],
    ["-n100001", "x".repeat(100002), 100001],
  ]) {
    const r = await b.exec(`split ${opts} - part`, { stdin });
    const expected = pieces === 100000 ? "output file suffixes exhausted at 676 files"
      : `too many output files (${pieces}), limit is 100000`;
    assert.deepEqual([r.exitCode, r.stdout, r.stderr], [1, "", `split: ${expected}\n`], opts);
    assert.equal(await b.fs.readFile("/partaa"), "keep");
    assert.deepEqual(b.fs.getAllPaths().filter(p => p.startsWith("/part")), ["/partaa"]);
  }
});

test("chunk count checks the actual number of fixed-width pieces", async () => {
  const b = new Bash({ cwd: "/" });
  const script = "split -n11 -a1 -d";
  const ok = await b.exec(script, { stdin: "1234567890123456789" });
  assert.equal(ok.exitCode, 0, ok.stderr);
  assert.equal(await b.fs.readFile("/x9"), "9");
  const exhausted = await b.exec(script, { stdin: "abcdefghijklmnopqrstuv" });
  assert.equal(exhausted.exitCode, 1);
  assert.equal(await b.fs.readFile("/x0"), "12");
});
