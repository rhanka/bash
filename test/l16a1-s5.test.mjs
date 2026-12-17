import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, InMemoryFs, INTERNAL } from "./kt.mjs";
import streams from "./cases/l16a1-s5/18-streams.case.json" with { type: "json" };

const packed = Buffer.from(streams.files["/a.gz"].base64, "base64");
const files = { "/a.gz": packed, "/a": "abc" };

function slices(onYield, onDone) {
  return { onEngine({ Fiber }) {
    const run = Fiber.prototype.run;
    Fiber.prototype.run = function () {
      const step = run.call(this, 1n);
      if (step.tag === "out-of-fuel") onYield?.();
      if (step.tag === "done") onDone?.(step.val);
      return step;
    };
  } };
}

for (const [name, exact] of [
  ["maxArchiveBytes", 6], ["maxArchiveCompressedBytes", 2 * packed.length],
  ["maxArchiveEntryBytes", 3], ["maxArchiveEntries", 2],
]) {
  test("gzip and zcat enforce " + name + " across operands", async () => {
    for (const script of ["gzip -c a a", "zcat a.gz a.gz"]) {
      for (const over of [0, 1]) {
        let terminal;
        const sh = new Bash({ files, cwd: "/", executionLimits: { [name]: exact - over },
          [INTERNAL]: slices(null, r => { terminal = r; }) });
        const r = await sh.exec(script);
        assert.equal(r.exitCode, over ? 126 : 0, script + r.stderr);
        if (over) assert.equal(terminal.limitName, name);
        else if (script.startsWith("gzip")) {
          assert.equal(r.stdoutKind, "bytes");
          assert.deepEqual(Buffer.from(r.stdout, "latin1"), Buffer.concat([packed, packed]));
        } else assert.equal(r.stdout, "abcabc");
      }
    }
  });
}

test("gunzip preflights archive, input and stdout limits without publishing a prefix", async () => {
  for (const [name, exact] of [
    ["maxArchiveBytes", 3], ["maxArchiveCompressedBytes", packed.length],
    ["maxArchiveEntryBytes", 3], ["maxArchiveEntries", 1],
    ["maxInputBytes", packed.length], ["maxOutputSize", 3],
  ]) {
    const run = value => new Bash({ files, cwd: "/", executionLimits: { [name]: value } })
      .exec("gunzip -c a.gz");
    const ok = await run(exact);
    assert.deepEqual([ok.exitCode, ok.stdout], [0, "abc"], name);
    const over = await run(exact - 1);
    assert.deepEqual([over.exitCode, over.stdout], [126, ""], name);
  }
});

test("a damaged second member cannot replace its destination or leak the first", async () => {
  const corrupt = Buffer.from(packed);
  corrupt[corrupt.length - 8] ^= 1;
  const bad = Buffer.concat([packed, corrupt]);
  const sh = new Bash({ cwd: "/", files: { ...files, "/b.gz": bad, "/b": "old" } });
  const result = await sh.exec("gunzip -f b.gz");
  assert.equal(result.exitCode, 1);
  assert.equal(await sh.fs.readFile("/b"), "old");
  assert.deepEqual(Buffer.from(await sh.fs.readFileBuffer("/b.gz")), bad);
  const r = await sh.exec("zcat -q b.gz absent a.gz");
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [1, "abc", "zcat: absent: No such file or directory\n"]);
});

test("tiny fuel resumes lazy binary input, mixed operands and long stdout", async () => {
  let reads = 0, yields = 0;
  const binary = Buffer.from(Array.from({ length: 8192 }, (_, i) => i & 255));
  const sh = new Bash({ cwd: "/", files: { "/x": async () => { reads++; return binary; } },
    [INTERNAL]: slices(() => yields++) });
  const r = await sh.exec("gzip -c x - x | zcat | base64 -w0", { stdin: "X\0Y" });
  assert.deepEqual([r.exitCode, r.stderr, reads], [0, "", 1]);
  assert.deepEqual(Buffer.from(r.stdout, "base64"), Buffer.concat([binary, Buffer.from("X\0Y"), binary]));
  assert.ok(yields > 10);
});

test("a mounted file survives suspended writes and reads with one unit of fuel", async () => {
  const raw = "xyz".repeat(400);
  const fs = new InMemoryFs({ "/x": raw });
  const sh = new Bash({ cwd: "/", fs, [INTERNAL]: slices() });
  const r = await sh.exec("gzip -fk x && gunzip -f x.gz");
  assert.deepEqual([r.exitCode, r.stderr], [0, ""]);
  assert.equal(await fs.readFile("/x"), raw);
  assert.equal(await fs.exists("/x.gz"), false);
});

test("recursive snapshots skip links and enforce depth before descending", async () => {
  const root = "d/".repeat(60);
  for (const maxTraversalDepth of [60, 59]) {
    const sh = new Bash({ cwd: "/", files: { ["/" + root + "x"]: "x" },
      executionLimits: { maxTraversalDepth }, [INTERNAL]: slices() });
    const r = await sh.exec("ln -s . d/loop; gzip -rk d");
    assert.equal(r.exitCode, maxTraversalDepth === 60 ? 0 : 126, r.stderr);
    assert.equal(await sh.fs.exists("/" + root + "x.gz"), maxTraversalDepth === 60);
  }
});

test("cancellation during compression releases the frame before any file commit", async () => {
  const ac = new AbortController();
  let yields = 0;
  const sh = new Bash({ cwd: "/", files: { "/big": "y".repeat(32768) },
    [INTERNAL]: slices(() => { if (++yields === 24) ac.abort(); }) });
  const r = await sh.exec("gzip big", { signal: ac.signal });
  assert.deepEqual([r.exitCode, r.stdout], [124, ""]);
  assert.equal(await sh.fs.exists("/big.gz"), false);
  assert.equal((await sh.exec("wc -c < big")).stdout.trim(), "32768");
});

test("a high expansion member hits the entry cap before replacing its source", async () => {
  const text = "z".repeat(65536);
  const writer = new Bash({ cwd: "/", files: { "/f": text } });
  const r = await writer.exec("gzip -c f");
  const compressed = Buffer.from(r.stdout, "latin1");
  assert.ok(compressed.length < 1024);
  for (const cap of [text.length - 1, text.length]) {
    const sh = new Bash({ cwd: "/", files: { "/f.gz": compressed },
      executionLimits: { maxArchiveEntryBytes: cap } });
    const result = await sh.exec("gunzip f.gz");
    if (cap < text.length) {
      assert.deepEqual([result.exitCode, result.stdout], [126, ""]);
      assert.equal(await sh.fs.exists("/f"), false);
      assert.deepEqual(Buffer.from(await sh.fs.readFileBuffer("/f.gz")), compressed);
    } else {
      assert.equal(result.exitCode, 0, result.stderr);
      assert.equal(await sh.fs.readFile("/f"), text);
    }
  }
});

test("no truncated header or trailer publishes data", async () => {
  const sh = new Bash({ cwd: "/" });
  for (let n = 0; n < packed.length; ++n) {
    const r = await sh.exec("zcat", {
      stdin: packed.subarray(0, n).toString("latin1"), stdinKind: "bytes",
    });
    assert.deepEqual([r.exitCode, r.stdout], [1, ""], String(n));
  }
});

test("one tick resumes gzip reports without repeating a header or replacement", async () => {
  const name = "x".repeat(5000);
  const sh = new Bash({ cwd: "/", files: { ["/d/" + name]: "abc" }, [INTERNAL]: slices() });
  const write = await sh.exec("gzip -rvk d");
  assert.deepEqual([write.exitCode, write.stderr], [0, "/d/" + name + ":\t-666.7% -- replaced with " + name + ".gz\n"]);
  const list = await sh.exec("gzip -l missing d/" + name + ".gz");
  assert.equal(list.exitCode, 1);
  assert.equal(list.stderr, "gzip: missing: No such file or directory\n");
  assert.equal(list.stdout, "  compressed uncompressed  ratio uncompressed_name\n" +
    "        23          3 -666.7% d/" + name + "\n");
});
