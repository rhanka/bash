import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, InMemoryFs, INTERNAL } from "./kt.mjs";

const files = { "/p/a/b": "x" };

for (const [name, exact] of [
  ["maxTraversalEntries", 2],
  ["maxTraversalDepth", 2],
  ["maxTraversalWork", 4],
]) {
  test(`du counts hidden descendants against ${name}`, async () => {
    const run = (limit) => new Bash({
      cwd: "/p", files, executionLimits: { [name]: limit },
    }).exec("du -sh --max-depth=0");
    const ok = await run(exact);
    assert.deepEqual([ok.exitCode, ok.stdout, ok.stderr], [0, "1\t.\n", ""]);
    const over = await run(exact - 1);
    assert.deepEqual([over.exitCode, over.stdout, over.stderr], [126, "", `bash: ${name} exceeded\n`]);
  });
}

test("du checks the entire output before publishing a prefix", async () => {
  const run = (maxOutputSize) => new Bash({
    cwd: "/p", files, executionLimits: { maxOutputSize },
  }).exec("du");
  const ok = await run(8);
  assert.deepEqual([ok.exitCode, ok.stdout], [0, "1\ta\n1\t.\n"]);
  const over = await run(7);
  assert.deepEqual([over.exitCode, over.stdout], [126, ""]);
});

test("du sums raw bytes before rounding and counts repeated roots after errors", async () => {
  const bash = new Bash({ cwd: "/p", files: {
    "/p/d/.raw": new Uint8Array(513).fill(255), "/p/d/b": new Uint8Array(511), "/p/e": "",
  } });
  const r = await bash.exec("du -c d miss e d");
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [
    1, "1\td\n1\te\n1\td\n2\ttotal\n", "du: cannot access 'miss': No such file or directory\n",
  ]);
  const human = await bash.exec("du -ch d e d");
  assert.equal(human.stdout, "1.0K\td\n0\te\n1.0K\td\n2.0K\ttotal\n");
});

test("du preserves sorted postorder and labels across one-unit fuel slices", async () => {
  const names = Array.from({ length: 800 }, (_, i) => (i % 2 ? "z" : "Z") + String(i).padStart(4, "0"));
  let yields = 0;
  const bash = new Bash({
    cwd: "/p", files: Object.fromEntries(names.map(name => ["/p/d/" + name, "x"])),
    [INTERNAL]: { onEngine({ Fiber }) {
      const run = Fiber.prototype.run;
      Fiber.prototype.run = function () {
        const r = run.call(this, 1n);
        if (r.tag === "out-of-fuel") yields++;
        return r;
      };
    } },
  });
  const r = await bash.exec("du -ah --max-depth=0 d/");
  assert.deepEqual([r.exitCode, r.stderr], [0, ""]);
  assert.equal(r.stdout, names.map(name => "1\td//" + name + "\n").join("") + "800\td/\n");
  assert.ok(yields > 10);
});

test("du resumes lazy directory metadata and never follows link leaves", async () => {
  let calls = 0;
  const bash = new Bash({ cwd: "/p", files: { "/p/d/lazy": async () => {
    calls++;
    return "x".repeat(1048576);
  } } });
  const r = await bash.exec("ln -s .. d/up; ln -s missing d/link; du -ah d");
  assert.deepEqual([r.exitCode, r.stderr, calls], [0, "", 1]);
  assert.equal(r.stdout, "1.0M\td/lazy\n7\td/link\n2\td/up\n1.0M\td\n");
});

test("du uses mounted metadata and keeps display paths relative", async () => {
  const ram = new InMemoryFs({ "/d/x/a": "abc", "/d/b": "b" });
  const calls = [];
  const fs = {
    lstat: ram.lstat.bind(ram),
    stat: ram.stat.bind(ram),
    async readdirWithFileTypes(path) {
      calls.push(path);
      return ram.readdirWithFileTypes(path);
    },
  };
  const r = await new Bash({ cwd: "/", fs }).exec("du -ah d");
  assert.deepEqual([r.exitCode, r.stderr, calls], [0, "", ["/d", "/d/x"]]);
  assert.equal(r.stdout, "1\td/b\n3\td/x/a\n3\td/x\n4\td\n");
});

test("du cancellation during a suspended listing drops the pending totals", async () => {
  const ac = new AbortController();
  const ram = new InMemoryFs(files);
  const fs = {
    lstat: ram.lstat.bind(ram),
    stat: ram.stat.bind(ram),
    async readdirWithFileTypes(path) {
      if (path === "/p/a") ac.abort();
      return ram.readdirWithFileTypes(path);
    },
  };
  const r = await new Bash({ cwd: "/", fs }).exec("du -c p", { signal: ac.signal });
  assert.deepEqual([r.exitCode, r.stdout], [124, ""]);
});

test("du flushes successful operands before diagnostics in operand order", async () => {
  const r = await new Bash({ cwd: "/p", files }).exec("du missing a other 2>&1");
  assert.deepEqual([r.exitCode, r.stderr, r.stdout], [
    1, "", "1\ta\ndu: cannot access 'missing': No such file or directory\n" +
      "du: cannot access 'other': No such file or directory\n",
  ]);
});

test("du orders lowercase before uppercase on folded ties and applies invalid depth only to directories", async () => {
  const bash = new Bash({ cwd: "/p", files: {
    "/p/d/Z": "a", "/p/d/z": "bb", "/p/d/zZ": "ccc", "/p/d/A": "dddd",
  } });
  const r = await bash.exec("du -ah d --max-depth bad -c");
  assert.deepEqual([r.exitCode, r.stderr, r.stdout], [
    0, "", "4\td/A\n2\td/z\n1\td/Z\n3\td/zZ\n10\ttotal\n",
  ]);
});
