import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Bash, defineCommand, InMemoryFs } from "../host/index.js";

function mount(ram, beforeWrite = () => {}) {
  return {
    stat: ram.stat.bind(ram),
    readFileBuffer: ram.readFileBuffer.bind(ram),
    appendFile: ram.appendFile.bind(ram),
    async writeFile(path, bytes) {
      await beforeWrite(path);
      await ram.writeFile(path, bytes);
    },
  };
}

test("mounted scratch redirection resumes opening and writing across fuel slices", async () => {
  const input = "x".repeat(8192) + "café";
  const ram = new InMemoryFs({ "/input/source": input, "/scratch/note": "old" });
  const fs = mount(ram, () => new Promise((resolve) => setImmediate(resolve)));
  let pauses = 0;
  const bash = new Bash({ cwd: "/input", fs,
    [Symbol.for("@sentropic/bash.internal")]: { onEngine(engine) {
      const resume = engine.Fiber.prototype.resume;
      engine.Fiber.prototype.resume = function (...args) {
        const step = resume.apply(this, args);
        if (step.tag === "out-of-fuel") pauses++;
        return step;
      };
      const run = engine.Fiber.prototype.run;
      engine.Fiber.prototype.run = function () {
        const step = run.call(this, 1n);
        if (step.tag === "out-of-fuel") pauses++;
        return step;
      };
    } },
  });
  const result = await bash.exec("cat source > /scratch/note; cat /scratch/note", { rawScript: true });
  assert.deepEqual([result.stdout, result.stderr, result.exitCode], [input, "", 0]);
  assert.equal(await ram.readFile("/scratch/note"), input);
  assert.ok(pauses > 2);
});

test("aborting a mounted append releases the redirect sink and preserves completed writes", async () => {
  const payload = "x".repeat(8192);
  const ram = new InMemoryFs({ "/input/source": payload, "/scratch/note": "old" });
  const fs = mount(ram);
  const abort = new AbortController();
  let appends = 0;
  fs.appendFile = async (path, bytes) => {
    appends++;
    if (appends === 2) {
      abort.abort();
      throw new Error("late append failure");
    }
    await ram.appendFile(path, bytes);
  };
  const bash = new Bash({ cwd: "/input", fs });
  const result = await bash.exec("printf prior > /scratch/earlier; cat source > /scratch/note", {
    signal: abort.signal, rawScript: true,
  });
  assert.deepEqual([result.stdout, result.stderr, result.exitCode], ["", "bash: execution aborted\n", 124]);
  assert.equal(await ram.readFile("/scratch/earlier"), "prior");
  assert.equal(await ram.readFile("/scratch/note"), "");
  assert.equal((await bash.exec("printf next")).stdout, "next");
});

test("a refused mounted opening write rejects before dispatch and preserves prior effects", async () => {
  const fixture = JSON.parse(readFileSync(new URL("./cases/la1/readonly-order.case.json", import.meta.url), "utf8"));
  const ram = new InMemoryFs(fixture.files);
  await ram.mkdir("/scratch");
  let denied = 0;
  let calls = 0;
  const fs = mount(ram, (path) => {
    if (path !== "/input/new") return;
    denied++;
    throw Object.assign(new Error("fixture refusal"), { code: "EROFS" });
  });
  const spy = defineCommand("mcp_read", async () => {
    calls++;
    return { stdout: "read", stderr: "", exitCode: 0 };
  }, { trusted: false });
  const bash = new Bash({ cwd: fixture.cwd, fs, customCommands: [spy] });
  const exec = (script) => bash.exec(script, { rawScript: true });
  for (const script of [fixture.steps[0].script, "mcp_read '{}' > /scratch/../input/new"]) {
    await assert.rejects(exec(script), (error) => error.constructor === Error && error.code === undefined &&
      error.message === "EROFS: read-only file system, write '/input/new'");
    assert.equal(calls, 0);
    const result = await exec(fixture.steps[1].script);
    assert.deepEqual([result.stdout, result.stderr, result.exitCode], ["x", "", 0]);
  }
  assert.equal(denied, 2);
  assert.equal((await exec("mcp_read '{}'")).stdout, "read");
  assert.equal(calls, 1);
});

test("agent snapshot preflights paths and copies caller bytes within construction limits", async () => {
  const { snapshotAgentFiles } = await import("../host/core/agent.js");
  const snapshot = (files, overrides = {}) => snapshotAgentFiles(files, {
    maxFileSystemBytes: 8192, maxStringLength: 1024, maxTraversalEntries: 32,
    maxTraversalDepth: 4, maxWorkUnits: 100, ...overrides,
  }, 16384);
  for (const path of ["x", "/input", "/input2/x", "/input/a/", "/input//x",
    "/input/./x", "/input/../x", "/input/x\0", "/input/\ud800"]) {
    assert.throws(() => snapshot({ [path]: "" }), { name: "TypeError", message: "invalid agent input path" });
  }
  for (const files of [{ "/input/a": "", "/input/a/b": "" }, { "/input/a/b": "", "/input/a": "" }]) {
    assert.throws(() => snapshot(files), { name: "TypeError", message: "invalid agent input path" });
  }
  const bytes = Buffer.from("ok");
  const files = snapshot({ "/input/a": bytes });
  bytes[0] = 0;
  assert.deepEqual(files.get("/input/a"), Uint8Array.of(111, 107));
  assert.throws(() => snapshot({ "/input/a": "é".repeat(32) }, { maxFileSystemBytes: 64 }), /maxFileSystemBytes/);
  assert.throws(() => snapshot({ "/input/a": "", "/input/b": "" }, { maxTraversalEntries: 1 }), /maxTraversalEntries/);
  assert.throws(() => snapshot({ "/input/a": "" }, { maxWorkUnits: 1 }), /maxWorkUnits/);
});

test("private agent workspace guards aliased mutations and retains isolated scratch", async () => {
  const { createFacade } = await import("../host/core/facade.js");
  const { nodeKernelModule } = await import("../host/node/load.js");
  const { createAgentWorkspace } = createFacade({ syncModule: () => null, asyncModule: async () => nodeKernelModule() });
  const bytes = Buffer.from("seed");
  const { fs, ready } = createAgentWorkspace({ "/input/sub/file": bytes });
  assert.throws(() => fs.getAllPaths(), /agent workspace is not ready/);
  bytes.fill(0);
  assert.equal(await fs.readFile("sub/file"), "seed");
  await ready;
  assert.equal((await fs.stat("/input/sub")).mode, 0o755);
  assert.equal((await fs.stat("/input/sub/file")).mode, 0o644);
  assert.equal(typeof fs.writeFileSync, "undefined");
  const shell = new Bash({ cwd: "/input", fs });
  assert.equal((await shell.exec("printf note > ../scratch//./note")).exitCode, 0);
  assert.equal(await shell.fs.readFile("/scratch/note"), "note");
  await shell.fs.writeFile("../scratch//./public", "guarded");
  assert.equal(await shell.fs.readFile("/scratch/public"), "guarded");
  for (const mutate of [
    () => shell.fs.writeFile("/scratch/../input/new", "x"),
    () => shell.fs.appendFile("/scratch-prefix/x", "x"),
    () => shell.fs.rm("/scratch/.", { recursive: true }),
    () => shell.fs.mv("/input/sub/file", "/scratch/note"),
    () => shell.fs.mv("/scratch/note", "/input/sub/file"),
    () => shell.fs.link("/input/sub/file", "/scratch/note"),
    () => shell.fs.cp("/input/sub/file", "/scratch/note"),
  ]) await assert.rejects(mutate, { code: "EROFS" });
  assert.equal((await shell.exec("printf x > ''", { rawScript: true })).stderr, "bash: : Is a directory\n");
  assert.equal(await shell.fs.readFile("/input/sub/file"), "seed");
  assert.equal(await shell.fs.readFile("/scratch/note"), "note");
  const other = createAgentWorkspace({});
  assert.deepEqual(await other.fs.readdir("/scratch"), []);
  assert.equal(await other.fs.exists("/input"), true);
});

test("the workspace checks the public write byte cap before changing a file", async () => {
  const { createFacade } = await import("../host/core/facade.js");
  const { nodeLoader } = await import("../host/node/load.js");
  const { createAgentWorkspace } = createFacade(nodeLoader);
  const cap = 2 * 1024 * 1024;
  const { fs } = createAgentWorkspace({}, "contain", { maxFileSystemBytes: cap });
  await fs.writeFile("/scratch/note", "before");
  for (const operation of ["writeFile", "appendFile"]) {
    await assert.rejects(fs[operation]("/scratch/note", "é".repeat(cap / 2 + 1)), /maxFileSystemBytes/);
    assert.equal(await fs.readFile("/scratch/note"), "before");
  }
});

for (const limit of ["maxTraversalEntries", "maxTraversalWork"]) {
  test(`the mounted workspace stops execution when ${limit} is exceeded`, async () => {
    const { createFacade } = await import("../host/core/facade.js");
    const { nodeLoader } = await import("../host/node/load.js");
    const { createAgentWorkspace } = createFacade(nodeLoader);
    const { fs } = createAgentWorkspace({}, "normal", { [limit]: 1 });
    await fs.writeFile("/scratch/a", "");
    await fs.writeFile("/scratch/b", "");
    const bash = new Bash({ cwd: "/input", fs });
    const { stdout, stderr, exitCode } = await bash.exec("ls /scratch; printf after", { rawScript: true });
    assert.deepEqual([stdout, stderr, exitCode], ["", `bash: ${limit} exceeded\n`, 126]);
  });
}
