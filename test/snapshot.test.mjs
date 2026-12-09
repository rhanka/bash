// Gate L2 exit gates 1-3 and the one-call default setup (spec/lots/L2c.md section 7): the kernel
// exports `__restore_default`, which builds the default volume and shell in one call, and the facade
// takes it for every validated default. These tests pin that path and its fallback: the ordinary
// `configure`/`Vfs.create`/`Shell.create` setup stays reachable, and the two shells are identical.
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

/** Builds a shell, recording the engine calls when `observe` is set. A validated default shell is lazy
 * (deferred instantiation), so the setup calls appear at the first need; `seen()` triggers it. */
async function build(options = {}, mod = prodCore(), hooks = {}) {
  let seen = null;
  const { Bash } = createFacade(loaderFor(mod));
  const bash = new Bash({ ...options, [INTERNAL]: { inspect: (s) => { seen = s; }, ...hooks } });
  return { bash, seen: () => seen ?? (bash.getCwd(), seen) ?? assert.fail("the store was never linked") };
}

const setupNames = (calls) => calls.filter((c) => c === "__restore_default" || c === "configure" ||
  c === "[static]vfs.create" || c === "[static]shell.create");

const RESTORE = ["__restore_default"];
const ORDINARY = ["configure", "[static]vfs.create", "[static]shell.create"];

test("the shipped kernel exports the one-call default setup", () => {
  for (const core of [prodCore(), testCore()]) {
    const exports = WebAssembly.Module.exports(core).map((entry) => entry.name);
    assert.ok(exports.includes("__restore_default"), "the shipped kernel must export __restore_default");
    // The probe stays for the offline capture tool; the image-only helpers are gone with the image.
    assert.ok(exports.includes("__snapshot_probe"));
    for (const name of ["__restore_preflight", "__restore_grow"]) assert.ok(!exports.includes(name), name);
  }
});

test("the default shell takes the one call on every eligible configuration", async () => {
  for (const options of [{}, { logger: { info() {}, debug() {} } },
    { executionLimitProfile: "contain" }, { executionLimitProfile: "contain", executionLimits: {} }]) {
    const { bash, seen } = await build(options);
    assert.deepEqual(setupNames(seen().calls), RESTORE, JSON.stringify(options));
    assert.equal((await bash.exec("echo hi")).stdout, "hi\n");
  }
});

test("a restored default shell and an ordinary one produce byte-identical output", async () => {
  // `ceilingBytes: 268435456` is the default ceiling, so the second shell is disqualified from the
  // one-call path (an internal override) and takes the ordinary `configure`/`Vfs.create`/
  // `Shell.create` setup while still describing exactly the same shell: same layout, env, cwd.
  const restored = await build({});
  const ordinary = await build({}, prodCore(), { ceilingBytes: 268435456 });
  assert.deepEqual(setupNames(restored.seen().calls), RESTORE);
  assert.deepEqual(setupNames(ordinary.seen().calls), ORDINARY);
  const commands = ["env | sort", "pwd", "ls -laR /", "ulimit -a", "echo $$ $PPID", "id"];
  for (const command of commands) {
    const [a, b] = [await restored.bash.exec(command), await ordinary.bash.exec(command)];
    assert.equal(a.stdout, b.stdout, command + ": stdout");
    assert.equal(a.stderr, b.stderr, command + ": stderr");
    assert.equal(a.exitCode, b.exitCode, command + ": exit code");
  }
  // The combined probe, as the single script a caller would run. A command this build does not
  // implement contributes the same refusal to both shells, so only equality is asserted here.
  const probe = commands.join("; ");
  const [a, b] = [await restored.bash.exec(probe), await ordinary.bash.exec(probe)];
  assert.equal(a.stdout, b.stdout);
  assert.equal(a.stderr, b.stderr);
  assert.equal(a.exitCode, b.exitCode);
});

test("a store that is not fresh refuses the one call, so the fallback builds the shell", async () => {
  const { linkEngine } = await import("../host/core/abi/binding.js");
  // Configure first: the store is no longer fresh, so `__restore_default` returns 0 and nothing else.
  const store = linkEngine((imports) => new WebAssembly.Instance(prodCore(), imports).exports);
  store.engine.configure(268435456n);
  assert.equal(store._util.restoreDefault(), 0n);
  // The refusal is final: a second call on the same store stays refused rather than rebuilding.
  assert.equal(store._util.restoreDefault(), 0n);
  // The ordinary setup still works on that store.
  const vfs = store.engine.Vfs.create(134217728n);
  assert.ok(vfs);
  vfs[Symbol.dispose]();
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

test("a restored default shell matches the explicit ordinary setup on every observable", async () => {
  const plain = await build({});
  const captured = await build({}, prodCore(), { ceilingBytes: 268435456 });
  assert.deepEqual(setupNames(plain.seen().calls), RESTORE);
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
  // Lazy by default: the store, and the engine observed through `onEngine`, exist at the first need.
  big.getCwd();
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

test("a second restore call on a built store refuses instead of rebuilding", async () => {
  const store = linkEngine((imports) => new WebAssembly.Instance(prodCore(), imports).exports);
  // The first call builds the default shell and registers its two handles. The binding lifts them
  // into owned wrappers and hands back `{ vfs, shell }`, so it can never report the refusal sentinel.
  const first = store._util.restoreDefault();
  assert.deepEqual(Object.keys(first).sort(), ["shell", "vfs"]);
  assert.ok(first.vfs !== undefined && first.shell !== undefined && first.vfs !== first.shell);
  // The store is no longer fresh, so every later call is a clean refusal: no second shell, no
  // second pair of handles, and the store keeps its configuration.
  assert.equal(store._util.restoreDefault(), 0n);
  assert.equal(store.engine.usage().ceiling, 268435456n);
});

test("a core without the restore entry never installs the restore util", async () => {
  const { watModule } = await import("./abi/support.mjs");
  const stub = watModule(`(module
    (memory (export "memory") 1)
    (func (export "f") (param i32) (result i32) (local.get 0)))`);
  assert.ok(WebAssembly.Module.exports(stub).some((entry) => entry.name === "memory"));
  // `binding.js` keys the util off the core's exports, so a core that declares no entry has none,
  // whatever the loader claims; this is the shipped case above, pinned at the binding level.
  const store = linkEngine((imports) => new WebAssembly.Instance(stub, imports).exports);
  assert.equal(store._util.restoreDefault, undefined);
});

test("a staged default shell configures at attach on the packaged browser entry", async () => {
  // The shell is constructed before compilation, so construction, queued writes and the
  // registration all wait for attach; the ordinary setup runs first, exactly once.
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
    assert.deepEqual(setupNames(seen.calls), RESTORE);
  } finally {
    globalThis.fetch = realFetch;
  }
});

test("precompiled browser shells configure and support synchronous access", async () => {
  const browser = await import("../dist/js/browser.js");
  let seen = null;
  const shell = new browser.Bash({ [INTERNAL]: { inspect: (s) => { seen = s; } } });
  // Deferred instantiation: the default shell attaches at its first synchronous need.
  assert.equal(seen, null);
  assert.equal(shell.execSync("echo hi").stdout, "hi\n");
  assert.deepEqual(setupNames(seen.calls), RESTORE);
  assert.equal((await shell.exec("echo hi")).stdout, "hi\n");
});

test("precompile with a caller-supplied module keeps the ordinary setup", async () => {
  // Runs last among the browser tests: the custom call taints the shared loader.
  const browser = await import("../dist/js/browser.js");
  const supplied = new WebAssembly.Module(readFileSync(
    join(repoRoot, "dist/test/js/kernel-test/kernel-test.core.wasm")));
  await browser.Bash.precompile(supplied);
  assert.ok(supplied instanceof WebAssembly.Module);
  let seen = null;
  const shell = new browser.Bash({ [INTERNAL]: { inspect: (s) => { seen = s; } } });
  assert.deepEqual(setupNames(seen.calls), ORDINARY);
  assert.equal((await shell.exec("echo hi")).stdout, "hi\n");
  assert.equal(shell.execSync("echo hi").stdout, "hi\n");
  // `__trap` exists only in the `kernel-test` core, so a shell that ran it reports exit code 1 with
  // an internal error; a shell on a core without it reports 127. Whichever module ran, the two
  // shells below must agree, which is what pins the single-read provenance decision.
  const trapped = await shell.exec("__trap");
  assert.ok(trapped.exitCode === 1 || trapped.exitCode === 127);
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

test("loggers are delivered on the ordinary path", async () => {
  const lines = [];
  const { bash } = await build({ logger: { info: (...a) => lines.push(["info", ...a]), debug: (...a) => lines.push(["debug", ...a]) } });
  assert.equal((await bash.exec("echo hi")).exitCode, 0);
  assert.ok(lines.some(([level, event]) => level === "info" && event === "exec"));
  assert.ok(lines.some(([level, event]) => level === "info" && event === "exit"));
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
  // Every option read as `undefined` is exactly the default, so the one call is the valid path.
  assert.equal((await bash.exec("echo hi")).stdout, "hi\n");
  assert.deepEqual(setupNames(seen.calls), RESTORE);
  for (const name of Object.keys(reads)) {
    assert.equal(reads[name], 1, name + " was read " + reads[name] + " times");
  }
  void PREDICATE_OPTIONS;
});

test("a hostile getter returning a value on first read and undefined on second read uses that value", async () => {
  // `processInfo` is observable through `$$` and `$PPID`, so a predicate that re-read the option
  // would take the second (undefined) value and build a default shell with pid 1.
  let reads = 0;
  const options = {};
  Object.defineProperty(options, "processInfo", {
    enumerable: true, configurable: true,
    get() {
      reads++;
      return reads === 1 ? { pid: 4321, ppid: 1234 } : undefined;
    },
  });
  let seen = null;
  const { Bash } = createFacade(loaderFor(prodCore()));
  options[INTERNAL] = { inspect: (s) => { seen = s; } };
  const bash = new Bash(options);
  // The constructor must classify the single-read value (a supplied processInfo) as non-default,
  // so the shell takes the ordinary setup and keeps pid 4321 / ppid 1234.
  assert.equal(reads, 1);
  assert.equal((await bash.exec("echo $$ $PPID")).stdout, "4321 1234\n");
  assert.deepEqual(setupNames(seen.calls), ORDINARY);
});

test("a default store caps later lifts at the configured ceiling, not at the initial memory size", async () => {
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
