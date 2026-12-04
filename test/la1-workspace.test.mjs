import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Bash, defineCommand, InMemoryFs } from "../host/index.js";
import { forAgent } from "../host/agent.js";
import { agentApi } from "../host/core/agent-api.js";
import { Instance } from "../host/core/instance.js";

test("the public pilot mounts only RAM and retains guarded scratch across execs", async (t) => {
  await Bash.precompile();
  const commands = [];
  const call = Instance.prototype.call;
  const engines = new Set();
  t.mock.method(Instance.prototype, "call", function (fn) {
    const engine = this.engine;
    if (!engines.has(engine)) {
      engines.add(engine);
      const spawn = engine.Fiber.spawn;
      t.mock.method(engine.Fiber, "spawn", function (...args) {
        commands.push(new TextDecoder().decode(args[2].script));
        return spawn.apply(this, args);
      });
    }
    return call.call(this, fn);
  });
  let calls = 0;
  const network = t.mock.method(globalThis, "fetch", () => assert.fail("host fetch called"));
  const key = "LA1_HOST_ONLY";
  t.mock.method(process, "getBuiltinModule", () => assert.fail("host module opened"));
  const previous = process.env[key];
  process.env[key] = "host only";
  t.after(() => { if (previous === undefined) delete process.env[key]; else process.env[key] = previous; });
  const file = "quiet\nMATCH café\nseparator\nMATCH final";
  const bash = forAgent({ files: { "/input/source note": file }, read: async () => { calls++; return null; } });
  assert.equal((await bash.exec("ls")).stdout, "source note\n");
  assert.equal((await bash.exec("cat 'source note'")).stdout, file);
  const cited = (await bash.exec("grep -n MATCH 'source note'")).stdout.trimEnd().split("\n").at(-1);
  assert.equal(cited, "4:MATCH final");
  for (const note of ["first long note", cited, ""]) {
    assert.equal((await bash.exec(`printf '%s' '${note}' > ../scratch//./note; cat /scratch/note`)).stdout, note);
    assert.equal(await bash.readFile("/scratch/note"), note);
  }
  for (const [operand, path] of [["'source note'", "/input/source note"], ["/input/new", "/input/new"],
    ["/scratch/../input/new", "/input/new"], ["/scratch-prefix/new", "/scratch-prefix/new"]]) {
    await assert.rejects(bash.exec(`mcp_read '{"key":"topic"}' > ${operand}`),
      (error) => error.constructor === Error && error.code === undefined &&
        error.message === `EROFS: read-only file system, write '${path}'`);
    assert.equal((await bash.exec("pwd")).stdout, "/input\n");
  }
  assert.equal(await bash.readFile("source note"), file);
  const diskPath = new URL("./cases/la1/isolation.case.json", import.meta.url).pathname;
  assert.ok(readFileSync(diskPath).length > 0);
  assert.equal((await bash.exec(`cat '${diskPath}'`)).stderr, `cat: ${diskPath}: No such file or directory\n`);
  assert.equal((await bash.exec(`printf '<%s>' "$${key}"`)).stdout, "<>");
  assert.equal((await bash.exec("printf first > /scratch/file")).exitCode, 0);
  const before = commands.length;
  for (const script of ["curl https://example.invalid", "sh -c pwd",
    "ls; printf x > /scratch/missing/note; printf after", "ls; printf x > /scratch/file/note; printf after"]) {
    const { stdout, stderr, exitCode } = await bash.exec(script);
    assert.deepEqual([stdout, stderr, exitCode], ["", "bash: agent script refused\n", 126]);
  }
  assert.equal(commands.length, before);
  assert.deepEqual((await bash.fs.readdir("/scratch")).sort(), ["file", "note"]);
  assert.equal((await bash.exec("cat /scratch/file")).stdout, "first");
  assert.deepEqual(await forAgent({ files: {}, read: async () => null }).fs.readdir("/scratch"), []);
  assert.deepEqual([calls, network.mock.callCount()], [0, 0]);
});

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
  const { createAgentWorkspace } = agentWorkspace(createFacade, { syncModule: () => null, asyncModule: async () => nodeKernelModule() });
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
  const { createAgentWorkspace } = agentWorkspace(createFacade, nodeLoader);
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
    const { createAgentWorkspace } = agentWorkspace(createFacade, nodeLoader);
    const { fs } = createAgentWorkspace({}, "normal", { [limit]: 1 });
    await fs.writeFile("/scratch/a", "");
    await fs.writeFile("/scratch/b", "");
    const bash = new Bash({ cwd: "/input", fs });
    const { stdout, stderr, exitCode } = await bash.exec("ls /scratch; printf after", { rawScript: true });
    assert.deepEqual([stdout, stderr, exitCode], ["", `bash: ${limit} exceeded\n`, 126]);
  });
}

function agentWorkspace(createFacade, loader) {
  const { Bash: Shell, InMemoryFs: Volume } = createFacade(loader);
  return agentApi(Shell, Volume);
}
