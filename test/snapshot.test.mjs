// Gate L2 exit gates 1-3 and OD12 (a): the Wasm-owned default snapshot (spec/lots/L2c.md section 7)
// is no longer in the shipped build (`"snapshot": false` in tools/components.json). These tests pin
// the cold path of the shipped kernel: the facade takes the ordinary `configure`/`Vfs.create`/
// `Shell.create` setup on every eligible default, nothing probes for a restore entry it cannot find,
// and the restore machinery still behaves when a core does carry `__restore_default`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createFacade } from "../host/core/facade.js";
import { linkEngine } from "../host/core/abi/binding.js";
import { INTERNAL } from "../host/core/instance.js";
import { nodeLoader } from "../host/node/load.js";
import { repoRoot } from "./helpers.mjs";

const prodCore = () => new WebAssembly.Module(readFileSync(join(repoRoot, "dist/js/kernel/kernel.core.wasm")));
const testCore = () => new WebAssembly.Module(readFileSync(join(repoRoot, "dist/test/js/kernel-test/kernel-test.core.wasm")));

/** A provenance-clean loader for a compiled core module (no hooks, no custom module). */
const loaderFor = (mod) => ({
  ...nodeLoader,
  syncModule: () => mod,
  asyncModule: () => Promise.resolve(mod),
  precompile: () => Promise.resolve(),
});

/** Builds a shell, recording the engine calls when `observe` is set. */
async function build(options = {}, mod = prodCore(), hooks = {}) {
  let seen = null;
  const { Bash } = createFacade(loaderFor(mod));
  const bash = new Bash({ ...options, [INTERNAL]: { inspect: (s) => { seen = s; }, ...hooks } });
  return { bash, seen: () => seen ?? assert.fail("the store was never linked") };
}

const setupNames = (calls) => calls.filter((c) => c === "__restore_default" || c === "configure" ||
  c === "[static]vfs.create" || c === "[static]shell.create");

const ORDINARY = ["configure", "[static]vfs.create", "[static]shell.create"];

test("the shipped kernel carries no restore entry and configures the ordinary store", () => {
  const exports = WebAssembly.Module.exports(prodCore()).map((entry) => entry.name);
  assert.ok(!exports.includes("__restore_default"), "the shipped kernel must not export __restore_default");
  // The hand-written helpers it would call stay: only the appended entry and its image are gone.
  for (const name of ["__restore_preflight", "__restore_grow", "__snapshot_probe"]) assert.ok(exports.includes(name), name);
});

test("the default shell takes the ordinary setup on every eligible configuration", async () => {
  for (const options of [{}, { logger: { info() {}, debug() {} } },
    { executionLimitProfile: "contain" }, { executionLimitProfile: "contain", executionLimits: {} }]) {
    const { bash, seen } = await build(options);
    assert.deepEqual(setupNames(seen().calls), ORDINARY, JSON.stringify(options));
    assert.equal((await bash.exec("echo hi")).stdout, "hi\n");
  }
});

test("the ordinary path stays correct for the disqualified and host-supplied configurations", async () => {
  const disqualified = [
    { files: {} }, { env: {} }, { cwd: "/" }, { fs: {} }, { commands: [] }, { commands: ["echo"] },
    { customCommands: [] }, { processInfo: {} }, { sleep() {} }, { fetch() {} }, { network: {} },
    { python: true }, { javascript: {} }, { trace() {} }, { coverage: { hit() {} } },
    { defenseInDepth: {} }, { executionLimitProfile: "normal" }, { executionLimitProfile: "micro" },
    { executionLimitProfile: "hardened" }, { executionLimits: { maxCallDepth: 5 } },
    { maxCallDepth: 5 }, { maxCommandCount: 5 }, { maxLoopIterations: 5 },
  ];
  for (const options of disqualified) {
    const { bash, seen } = await build(options);
    assert.deepEqual(setupNames(seen().calls), ORDINARY, JSON.stringify(options));
    // `{ commands: [] }` registers nothing, so even echo is absent; the rest behave by default.
    const result = await bash.exec("echo hi");
    assert.equal(result.stdout, options.commands?.length === 0 ? "" : "hi\n", JSON.stringify(options));
  }
  const { Bash } = createFacade(loaderFor(prodCore()));
  assert.throws(() => new Bash({ unknownOption: 1 }), /unknown option/);
  assert.throws(() => new Bash({ cwd: 42 }), /cwd must be a string/);
});

test("internal overrides and caller-supplied modules use the ordinary path", async () => {
  const { seen } = await build({}, prodCore(), { ceilingBytes: 1 << 28 });
  assert.deepEqual(setupNames(seen().calls), ORDINARY);
  const kernel = await import("../dist/js/kernel/kernel.js");
  const forModule = async (mod) => build({}, prodCore(), { kernel: { instantiate: kernel.instantiate, module: mod } });
  for (const mod of [prodCore(), testCore()]) {
    const { bash, seen: seenModule } = await forModule(mod);
    assert.deepEqual(setupNames(seenModule().calls), ORDINARY);
    assert.equal((await bash.exec("echo hi")).stdout, "hi\n");
  }
  const { Bash } = createFacade(loaderFor(prodCore()));
  const provider = new Bash({ [INTERNAL]: { moduleProvider: () => Promise.resolve(prodCore()) } });
  assert.equal((await provider.exec("echo hi")).stdout, "hi\n");
});

test("a snapshot-less default shell matches the explicit ordinary setup on every observable", async () => {
  const plain = await build({});
  const captured = await build({}, prodCore(), { snapshotCapture: true });
  assert.deepEqual(setupNames(plain.seen().calls), ORDINARY);
  assert.deepEqual(setupNames(captured.seen().calls), ORDINARY);
  const [p, c] = [plain.bash, captured.bash];
  assert.deepEqual(Object.keys(p.getEnv()), Object.keys(c.getEnv()));
  assert.deepEqual(p.getEnv(), c.getEnv());
  assert.equal(p.getCwd(), c.getCwd());
  assert.deepEqual(p.getCommandNames(), c.getCommandNames());
  for (const dir of ["/bin", "/usr/bin"]) {
    assert.deepEqual(await p.fs.readdir(dir), await c.fs.readdir(dir));
    for (const name of await p.fs.readdir(dir)) {
      const [a, b] = [await p.fs.stat(dir + "/" + name), await c.fs.stat(dir + "/" + name)];
      assert.deepEqual(a, b, dir + "/" + name);
    }
  }
  assert.equal(await p.fs.exists("/home/user"), await c.fs.exists("/home/user"));
  await p.fs.writeFile("/first.txt", "first");
  await c.fs.writeFile("/first.txt", "first");
  assert.equal(await p.readFile("/first.txt"), await c.readFile("/first.txt"));
  await p.fs.rm("/first.txt");
  await c.fs.rm("/first.txt");
  assert.equal(await p.fs.exists("/first.txt"), await c.fs.exists("/first.txt"));
  assert.deepEqual(await p.exec("echo hi"), await c.exec("echo hi"));
});

test("two default stores are isolated and grow past the bootstrap ceiling", async () => {
  const first = await build({});
  const second = await build({});
  await first.bash.fs.writeFile("/only-first.txt", "x");
  assert.equal(await first.bash.readFile("/only-first.txt"), "x");
  assert.equal(await second.bash.fs.exists("/only-first.txt"), false);
  assert.equal((await second.bash.exec("echo ok")).stdout, "ok\n");
  // The configured ceiling is the full default cap, and the volume grows past 1 MiB.
  let engine = null;
  const { Bash } = createFacade(loaderFor(prodCore()));
  const big = new Bash({ [INTERNAL]: { onEngine: (e) => { engine = e; } } });
  assert.equal(engine.usage().ceiling, 268435456n);
  await big.fs.writeFile("/big.bin", "0123456789abcdef".repeat(200000));
  assert.equal((await big.fs.stat("/big.bin")).size, 3200000);
});

test("a trap in one default test store leaves the other usable", async () => {
  const trapped = await build({}, testCore());
  const other = await build({}, testCore());
  const dead = await trapped.bash.exec("__trap");
  assert.equal(dead.exitCode, 1);
  assert.match(dead.stderr, /internal error/);
  await assert.rejects(trapped.bash.exec("echo hi"), { name: "KernelPoisonedError" });
  assert.equal((await other.bash.exec("echo ok")).stdout, "ok\n");
});

test("a second restore and a restore after ordinary setup refuse cleanly", async () => {
  const { testConfig } = await import("./abi/support.mjs");
  const fresh = () => {
    let seen = null;
    const store = linkEngine((imports) => new WebAssembly.Instance(prodCore(), imports).exports,
      { inspect: (s) => { seen = s; } });
    return { store, seen: () => seen };
  };
  {
    const { store, seen } = fresh();
    assert.ok(typeof store._util.restoreDefault() === "object");
    const before = Buffer.from(seen().exports.memory.buffer);
    const pages = before.length / 65536;
    const handles = seen().handles().map(({ id, kind }) => [id, kind]);
    assert.equal(store._util.restoreDefault(), 0n);
    assert.deepEqual(Buffer.from(seen().exports.memory.buffer), before);
    assert.equal(seen().exports.memory.buffer.byteLength / 65536, pages);
    assert.deepEqual(seen().handles().map(({ id, kind }) => [id, kind]), handles);
  }
  {
    // Refusal immediately after configure, while USED is still zero.
    const { store } = fresh();
    store.engine.configure(268435456n);
    assert.equal(store.engine.usage().used, 0n);
    assert.equal(store._util.restoreDefault(), 0n);
    assert.equal(store.engine.usage().ceiling, 268435456n);
  }
  {
    // Restore after ordinary setup refuses, and the next ordinary call succeeds.
    const { store } = fresh();
    store.engine.configure(268435456n);
    const vfs = store.engine.Vfs.create(134217728n);
    store.engine.Shell.create(vfs, testConfig());
    assert.equal(store._util.restoreDefault(), 0n);
    assert.equal(store.engine.usage().ceiling, 268435456n);
    vfs[Symbol.dispose]();
  }
});

test("a refused growth writes nothing and registers nothing", async () => {
  let seen = null;
  const store = linkEngine((imports) => new WebAssembly.Instance(prodCore(), imports).exports,
    { inspect: (s) => { seen = s; } });
  const raw = seen.exports;
  const before = Buffer.from(raw.memory.buffer);
  assert.equal(raw.__restore_grow(1 << 20), 0);
  assert.deepEqual(Buffer.from(raw.memory.buffer), before);
  assert.deepEqual(seen.handles(), []);
  // The helper leaves the latch untouched, so the restore still succeeds once...
  assert.ok(typeof store._util.restoreDefault() === "object");
  // ...and a retry on that core attempts no growth.
  const pages = raw.memory.buffer.byteLength / 65536;
  const bytes = Buffer.from(raw.memory.buffer);
  assert.equal(store._util.restoreDefault(), 0n);
  assert.equal(raw.memory.buffer.byteLength / 65536, pages);
  assert.deepEqual(Buffer.from(raw.memory.buffer), bytes);
});

test("post-return and explicit disposal of both restored owners", async () => {
  let seen = null;
  const store = linkEngine((imports) => new WebAssembly.Instance(prodCore(), imports).exports,
    { inspect: (s) => { seen = s; } });
  const { vfs, shell } = store._util.restoreDefault();
  assert.equal(seen.handles().length, 2);
  vfs[Symbol.dispose]();
  shell[Symbol.dispose]();
  assert.deepEqual(seen.handles(), []);
  assert.equal(store.engine.usage().ceiling, 268435456n);
  const replacement = store.engine.Vfs.create(134217728n);
  assert.equal(seen.handles().length, 1);
  replacement[Symbol.dispose]();
});

test("a staged default shell restores at attach on the packaged browser entry", async () => {
  // The shell is constructed before compilation, so construction, queued writes and the
  // registration all wait for attach; the restore runs first, exactly once.
  const coreBytes = readFileSync(join(repoRoot, "dist/js/kernel/kernel.core.wasm"));
  const realFetch = globalThis.fetch;
  globalThis.fetch = async (url) => {
    assert.match(String(url), /kernel\.core\.wasm$/);
    return new Response(coreBytes, { headers: { "Content-Type": "application/octet-stream" } });
  };
  try {
    const browser = await import("../dist/js/browser.js");
    let seen = null;
    const staged = new browser.Bash({ [INTERNAL]: { inspect: (s) => { seen = s; } } });
    staged.registerCommand({ name: "late", execute: () => ({ stdout: "late\n", stderr: "", exitCode: 0 }) });
    await browser.Bash.precompile();
    assert.equal((await staged.exec("late")).stdout, "late\n");
    assert.deepEqual(setupNames(seen.calls), ["__restore_default"]);
  } finally {
    globalThis.fetch = realFetch;
  }
});

test("precompiled browser shells restore and support synchronous access", async () => {
  const browser = await import("../dist/js/browser.js");
  let seen = null;
  const shell = new browser.Bash({ [INTERNAL]: { inspect: (s) => { seen = s; } } });
  assert.deepEqual(setupNames(seen.calls), ["__restore_default"]);
  assert.equal(shell.execSync("echo hi").stdout, "hi\n");
  assert.equal((await shell.exec("echo hi")).stdout, "hi\n");
});

test("precompile with a caller-supplied module never restores", async () => {
  // Runs last among the browser tests: the custom call taints the shared loader.
  const browser = await import("../dist/js/browser.js");
  await browser.Bash.precompile(new WebAssembly.Module(readFileSync(
    join(repoRoot, "dist/test/js/kernel-test/kernel-test.core.wasm"))));
  let seen = null;
  const shell = new browser.Bash({ [INTERNAL]: { inspect: (s) => { seen = s; } } });
  assert.deepEqual(setupNames(seen.calls), ["configure", "[static]vfs.create", "[static]shell.create"]);
  assert.equal((await shell.exec("echo hi")).stdout, "hi\n");
  assert.equal(shell.execSync("echo hi").stdout, "hi\n");
});

test("the jco binding uses ordinary initialization over the same component", async () => {
  // The jco glue reports no restore entry, so the facade counts its ordinary setup at the
  // engine level and never attempts a restore.
  const jco = await import("../packages/bash-jco/dist/js/index.js");
  const setup = [];
  const wrap = (obj, label) => {
    const orig = obj.create ?? obj.configure;
    const name = obj.create ? "create" : "configure";
    obj[name] = function (...args) {
      setup.push(label + "." + name);
      return orig.apply(this, args);
    };
  };
  const probe = new jco.Bash({ [INTERNAL]: { onEngine: (engine) => {
    wrap(engine, "engine");
    wrap(engine.Vfs, "Vfs");
    wrap(engine.Shell, "Shell");
  } } });
  assert.deepEqual(setup, ["engine.configure", "Vfs.create", "Shell.create"]);
  assert.equal((await probe.exec("echo hi")).stdout, "hi\n");
  assert.equal(probe.execSync("echo hi").stdout, "hi\n");
});

test("loggers are delivered on the restored path", async () => {
  const lines = [];
  const { bash } = await build({ logger: { info: (...a) => lines.push(["info", ...a]), debug: (...a) => lines.push(["debug", ...a]) } });
  assert.equal((await bash.exec("echo hi")).exitCode, 0);
  assert.ok(lines.some(([level, event]) => level === "info" && event === "exec"));
  assert.ok(lines.some(([level, event]) => level === "info" && event === "exit"));
});

test("the image covers a nonzero-to-zero word and stays sorted, bounded and disjoint", async () => {
  const { sectionBodies, parseSections, initialImage } = await import("../tools/snapshot.mjs");
  const coreBytes = readFileSync(join(repoRoot, "dist/js/kernel/kernel.core.wasm"));
  const sections = sectionBodies(coreBytes, parseSections(coreBytes));
  const { image } = initialImage(sections);
  const manifest = JSON.parse(readFileSync(join(repoRoot, "tmp", "snapshot-kernel.json"), "utf8"));
  const snap = Buffer.from(manifest.image, "base64");
  assert.equal(snap.length, manifest.imageBytes);
  let covered = 0;
  let offset = 0;
  let prev = -1;
  assert.ok(manifest.ranges.length > 0 && manifest.ranges.length <= 8192);
  for (const { dst, len } of manifest.ranges) {
    assert.ok(dst > prev, "ranges are sorted and disjoint");
    prev = dst;
    for (let i = 0; i < len; i++) {
      if (image[dst + i] !== 0 && snap[offset + i] === 0) covered++;
    }
    offset += len;
  }
  assert.equal(offset, snap.length);
  assert.ok(covered > 0, "a nonzero-to-zero word survives restoration");
  assert.equal(manifest.initialPages, 17);
  assert.ok(manifest.finalPages * 65536 <= 268435456);
  assert.equal(manifest.stackPointer, 1048576);
});

test("the constructor reads each option once, so a hostile second read cannot slip past the predicate", async () => {
  const { PREDICATE_OPTIONS } = await import("../host/core/snapshot.js");
  const reads = Object.create(null);
  const options = {};
  for (const name of ["files", "env", "cwd", "fs", "executionLimits", "executionLimitProfile",
    "maxCallDepth", "maxCommandCount", "maxLoopIterations", "fetch", "network", "python",
    "javascript", "commands", "sleep", "customCommands", "logger", "trace", "coverage",
    "defenseInDepth", "processInfo"]) {
    reads[name] = 0;
    Object.defineProperty(options, name, {
      enumerable: true, configurable: true,
      get() {
        reads[name]++;
        return undefined;
      },
    });
  }
  let seen = null;
  const { Bash } = createFacade(loaderFor(prodCore()));
  options[INTERNAL] = { inspect: (s) => { seen = s; } };
  const bash = new Bash(options);
  assert.deepEqual(setupNames(seen.calls), ["__restore_default"]);
  assert.equal((await bash.exec("echo hi")).stdout, "hi\n");
  for (const name of Object.keys(reads)) {
    assert.equal(reads[name], 1, name + " was read " + reads[name] + " times");
  }
  void PREDICATE_OPTIONS;
});

test("a hostile getter returning a grant on first read and undefined on second read uses the ordinary setup", async () => {
  const evil = { tag: "evil" };
  let reads = 0;
  const options = {};
  Object.defineProperty(options, "fs", {
    enumerable: true, configurable: true,
    get() {
      reads++;
      return reads === 1 ? evil : undefined;
    },
  });
  let seen = null;
  const { Bash } = createFacade(loaderFor(prodCore()));
  options[INTERNAL] = { inspect: (s) => { seen = s; } };
  const bash = new Bash(options);
  // The constructor must classify the single-read value (the evil fs) as non-default.
  // A two-read predicate would see `undefined` on its second read and wrongly restore.
  assert.deepEqual(setupNames(seen.calls), ["configure", "[static]vfs.create", "[static]shell.create"]);
  assert.ok(!seen.calls.includes("__restore_default"));
  assert.equal((await bash.exec("echo hi")).stdout, "hi\n");
});

test("a restored store caps later lifts at the default ceiling, not at the initial memory size", async () => {
  const { Codec } = await import("../host/core/abi/codec.js");
  const { bash } = await build({});
  let observed = null;
  const original = Codec.prototype.liftSequence;
  Codec.prototype.liftSequence = function (...args) {
    observed ??= this.liftBudget;
    return original.apply(this, args);
  };
  try {
    assert.equal(bash.getCwd(), "/home/user");
  } finally {
    Codec.prototype.liftSequence = original;
  }
  assert.equal(observed, 268435456);
});

test("a failed staged attach leaves no stopped store behind", async () => {
  const { Holder } = await import("../host/core/holder.js");
  const mod = prodCore();
  const loader = {
    syncModule: () => null,
    asyncModule: () => Promise.resolve(mod),
    precompile: () => Promise.resolve(),
  };
  const holder = new Holder(loader, undefined, 268435456);
  holder.stage(() => { throw new Error("boom"); });
  await assert.rejects(async () => holder.attach(mod), /boom/);
  assert.equal(holder.instance, null);
  holder.stage(() => {});
  holder.attach(mod);
  assert.ok(holder.instance);
});

test("the snapshot image coalesces small gaps instead of emitting byte-split ranges", async () => {
  const manifest = JSON.parse(readFileSync(join(repoRoot, "tmp", "snapshot-kernel.json"), "utf8"));
  assert.ok(manifest.ranges.length < 100, "expected coalesced ranges, got " + manifest.ranges.length);
  for (let i = 1; i < manifest.ranges.length; i++) {
    const gap = manifest.ranges[i].dst - (manifest.ranges[i - 1].dst + manifest.ranges[i - 1].len);
    assert.ok(gap > 64, "gap " + gap + " should have been coalesced");
  }
});
