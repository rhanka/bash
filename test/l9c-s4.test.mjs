import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, InMemoryFs, T, dec, enc, internal, module } from "./kt.mjs";
import { Instance } from "../host/core/instance.js";

const files = { "/p/.x": "", "/p/a/b": new Uint8Array([0, 255]), "/p/z": "" };

async function run(script, executionLimits, input = files) {
  return new Bash({ cwd: "/p", files: input, executionLimits }).exec(script);
}

test("tree counts hidden and non-directory entries against the traversal cap", async () => {
  const expected = ".\n`-- a\n\n1 directory\n";
  for (const [limit, exact] of [["maxTraversalEntries", 4], ["maxTraversalDepth", 1]]) {
    const ok = await run("tree -d", { [limit]: exact });
    assert.deepEqual([ok.exitCode, ok.stdout, ok.stderr], [0, expected, ""]);
    const over = await run("tree -d", { [limit]: exact - 1 });
    assert.deepEqual([over.exitCode, over.stdout, over.stderr], [126, "", "bash: " + limit + " exceeded\n"]);
  }
  const twice = await run("tree . .", { maxTraversalEntries: 7 });
  assert.equal(twice.exitCode, 126);
});

test("tree charges traversal work even for an entirely hidden listing", async () => {
  const hidden = { "/p/.x": "" };
  const ok = await run("tree", { maxTraversalWork: 5 }, hidden);
  assert.equal(ok.stdout, ".\n\n0 directories, 0 files\n");
  const over = await run("tree", { maxTraversalWork: 4 }, hidden);
  assert.deepEqual([over.exitCode, over.stderr], [126, "bash: maxTraversalWork exceeded\n"]);
});

test("tree checks the final summary against the output cap before flushing", async () => {
  const expected = ".\n|-- a\n|   `-- b\n`-- z\n\n1 directory, 2 files\n";
  const ok = await run("tree", { maxOutputSize: expected.length });
  assert.equal(ok.stdout, expected);
  const over = await run("tree", { maxOutputSize: expected.length - 1 });
  assert.deepEqual([over.exitCode, over.stdout], [126, ""]);
});

test("tree resumes mounted directory reads and orders lowercase before uppercase", async () => {
  const ram = new InMemoryFs({ "/p/A/f": "", "/p/a/g": "", "/p/z": "" });
  const reads = [];
  const fs = {
    lstat: ram.lstat.bind(ram),
    stat: ram.stat.bind(ram),
    async readdirWithFileTypes(path) {
      reads.push(path);
      const list = await ram.readdirWithFileTypes(path);
      return list.sort((a, b) => a.name < b.name ? -1 : 1);
    },
  };
  const result = await new Bash({ fs, cwd: "/p" }).exec("tree -f .");
  assert.deepEqual(reads, ["/p", "/p/a", "/p/A"]);
  assert.equal(result.exitCode, 0, result.stderr);
  assert.equal(result.stdout, ".\n|-- /p/a\n|   `-- /p/a/g\n|-- /p/A\n|   `-- /p/A/f\n`-- /p/z\n\n2 directories, 3 files\n");
});

test("tree yields while sorting and flushing a wide directory", async () => {
  const names = Array.from({ length: 180 }, (_, i) => "x".repeat(30) + String(i).padStart(3, "0"));
  const input = Object.fromEntries(names.map(n => ["/p/" + n, ""]));
  let pauses = 0;
  const bash = new Bash(T({ cwd: "/p", files: input }, {
    onEngine({ Fiber }) {
      const run = Fiber.prototype.run;
      Fiber.prototype.run = function () {
        const step = run.call(this, 1n);
        if (step.tag === "out-of-fuel") pauses++;
        return step;
      };
    },
  }));
  const result = await bash.exec("tree");
  assert.ok(pauses > names.length / 16);
  assert.equal(result.exitCode, 0, result.stderr);
  const rows = names.map((name, i) => (i + 1 === names.length ? "`-- " : "|-- ") + name);
  assert.equal(result.stdout, [".", ...rows, "", "0 directories, 180 files", ""].join("\n"));
});

test("cancelling a suspended tree releases its operand and VFS buffers", () => {
  const { engine } = new Instance(module, internal());
  engine.configure(2048n * 65_536n);
  const vfs = engine.Vfs.create(10_000_000n);
  vfs.mountHost(enc("/host"), 1);
  const shell = engine.Shell.create(vfs, {
    limits: { profile: "micro", overrides: [] }, grants: { customCommands: true, hostFs: true },
    customCommands: [], env: [], cwd: undefined, defaultLayout: false, trace: false, coverage: false,
  });
  const before = engine.usage().used;
  const fiber = engine.Fiber.spawn(shell, undefined, {
    script: enc("tree /host/" + "x".repeat(20_000)), args: [], env: [], replaceEnv: false, rawScript: false,
  });
  assert.equal(fiber.run(1_000_000n).tag, "host-call");
  assert.ok(engine.usage().used - before > 20_000n);
  assert.equal(fiber.cancel("aborted").status, "aborted");
  assert.equal(dec(fiber.takeStderr(1 << 20)), "bash: execution aborted\n");
  assert.ok(engine.usage().used - before < 10_000n);
});

test("tree resumes at the next root after errors and a directory link", async () => {
  const r = await run("ln -s a link; tree missing link ./a/ z");
  assert.equal(r.exitCode, 1);
  assert.equal(r.stderr, "tree: missing: No such file or directory\n");
  assert.equal(r.stdout, "link\n`-- b\n./a/\n`-- b\nz\n\n0 directories, 3 files\n");
});

test("tree fails with a typed limit on a mounted listing allocation error", async () => {
  const ram = new InMemoryFs({ "/p/a": "" });
  const fs = {
    lstat: ram.lstat.bind(ram),
    stat: ram.stat.bind(ram),
    async readdirWithFileTypes() { throw new Error("ENOSPC: simulated failure"); },
  };
  const r = await new Bash({ fs, cwd: "/" }).exec("tree p");
  assert.deepEqual([r.exitCode, r.stdout], [126, ""]);
  assert.match(r.stderr, /memory/i);
});

test("tree keeps typed paths and resumes siblings after mounted read errors", async () => {
  const ram = new InMemoryFs({ "/p/a/b/f": "", "/p/a/z": "", "/q/f": "", "/ok": "" });
  const fs = {
    stat: ram.stat.bind(ram),
    lstat: ram.lstat.bind(ram),
    async readdirWithFileTypes(path) {
      if (path === "/p/a/b" || path === "/q") throw new Error("EACCES: listing denied");
      return ram.readdirWithFileTypes(path);
    },
  };
  const r = await new Bash({ fs, cwd: "/" }).exec("tree ./p/ ./q ok");
  assert.equal(r.exitCode, 1);
  assert.equal(r.stderr, "tree: ./p/a/b: Permission denied\ntree: ./q: Permission denied\n");
  assert.equal(r.stdout, "./p/\n`-- a\n    |-- b\n    `-- z\n./q\nok\n\n2 directories, 2 files\n");
});
