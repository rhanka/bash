// Owner decision "instanciation différée": `new Bash()` no longer instantiates the kernel. Only the
// restorable default configuration is deferred (no branded fs, no shared isolation, no host mount); every
// other configuration keeps today's eager attach. These tests pin the four properties the deferral
// rests on: no instance at construction, byte-identical observables against an eager shell, staged work
// replayed in order, and a compaction before the first use that instantiates nothing.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { bashState, createFacade, defineCommand } from "../host/core/facade.js";
import { INTERNAL } from "../host/core/instance.js";
import { Bash as PublicBash } from "../host/index.js";
import { nodeLoader } from "../host/node/load.js";
import { repoRoot } from "./helpers.mjs";

// Count kernel constructions without a shipped counter: the binding instantiates through the global
// `WebAssembly.Instance`, so wrapping it here observes every construction this process makes.
let constructions = 0;
const RealInstance = globalThis.WebAssembly.Instance;
globalThis.WebAssembly.Instance = class extends RealInstance {
  constructor(...args) {
    constructions++;
    super(...args);
  }
};
const instanceCount = () => constructions;

const prodCore = () => new WebAssembly.Module(readFileSync(join(repoRoot, "dist/js/kernel/kernel.core.wasm")));
const loaderFor = (mod) => ({ ...nodeLoader, syncModule: () => mod, asyncModule: () => Promise.resolve(mod), precompile: () => Promise.resolve() });
const loader = loaderFor(prodCore());
const { Bash } = createFacade(loader);

/** The holder behind a shell, through the facade's private state. */
const holderOf = (bash) => bashState(bash).holder;
/** An eager default shell: an internal ceiling override disqualifies the restorable path. */
const eager = () => new Bash({ [INTERNAL]: { ceilingBytes: 268435456 } });

test("a default shell instantiates nothing, an eager one instantiates at construction", () => {
  const before = instanceCount();
  const lazy = new Bash();
  assert.equal(holderOf(lazy).instance, null, "the deferred holder starts unattached");
  assert.equal(holderOf(lazy).deferred, true);
  assert.equal(instanceCount(), before, "no Instance was constructed");
  const now = new Bash({ [INTERNAL]: { ceilingBytes: 268435456 } });
  assert.equal(holderOf(now).deferred, false);
  assert.notEqual(holderOf(now).instance, null);
  assert.equal(instanceCount(), before + 1, "the eager shell constructs exactly one Instance");
  // Every non-default configuration keeps the eager attach: a branded volume, a host mount and any
  // classified option are outside the delegation.
  for (const options of [{ fs: new (createFacade(loader).InMemoryFs)() }, { files: {} }, { env: { K: "V" } },
    { commands: ["echo"] }, { customCommands: [] }, { journal: true }]) {
    const count = instanceCount();
    const shell = new Bash(options);
    assert.equal(holderOf(shell).deferred, false, JSON.stringify(Object.keys(options)));
    assert.ok(instanceCount() > count, JSON.stringify(Object.keys(options)));
  }
});

test("the deferral covers the default configuration only", () => {
  // The owner's scope: no `fs`, no explicit `isolation`, no host mount, no other option. Each of these
  // takes the ordinary path and keeps the eager attach `new Bash()` had before the decision.
  const fs = new (createFacade(loader).InMemoryFs)();
  for (const options of [{ isolation: "separate", fs }, { fs }, { processInfo: { pid: 7 } },
    { trace: () => {} }, { sleep: () => 0 }]) {
    const count = instanceCount();
    const shell = new Bash(options);
    assert.equal(holderOf(shell).deferred, false, JSON.stringify(Object.keys(options)));
    assert.equal(instanceCount(), count + 1, JSON.stringify(Object.keys(options)));
  }
});

test("every synchronous accessor answers like an eager shell", async () => {
  const commands = ["ls -laR /", "env | sort", "pwd", "ulimit -a", "echo $$ $PPID", "id"];
  const lazy = new Bash();
  // Each accessor is the FIRST need of its own deferred shell: none relies on a previous attach.
  for (const [name, call] of [
    ["getEnv", (b) => b.getEnv()],
    ["getCwd", (b) => b.getCwd()],
    ["fs.getAllPaths", (b) => b.fs.getAllPaths()],
    ["fs.writeFileSync", (b) => { b.fs.writeFileSync("/w.txt", "w"); return b.fs.getAllPaths().includes("/w.txt"); }],
  ]) {
    const [fresh, reference] = [new Bash(), eager()];
    assert.equal(holderOf(fresh).instance, null, name + ": unattached before the access");
    assert.deepEqual(call(fresh), call(reference), name);
    assert.notEqual(holderOf(fresh).instance, null, name + ": attached by the access");
  }
  const result = (shell, command) => shell.exec(command).then((r) => [r.stdout, r.stderr, r.exitCode]);
  for (const command of commands) assert.deepEqual(await result(lazy, command), await result(eager(), command), command);
  const probe = commands.join("; ");
  assert.deepEqual(await result(new Bash(), probe), await result(eager(), probe));
});

test("writeFile attaches inside the call and is observed like an eager shell's, before and after its await", async () => {
  const lazy = new Bash();
  const now = eager();
  // The attach happens inside the call, before its promise settles, as the eager shell's store exists.
  // Each shell's FIRST write is compared before its await: the lazy one is the attaching write.
  const pending = lazy.writeFile("/await.txt", "awaited");
  const eagerFirst = now.writeFile("/await.txt", "awaited");
  assert.notEqual(holderOf(lazy).instance, null, "writeFile attached synchronously, before its await");
  assert.equal(lazy.fs.getAllPaths().includes("/await.txt"), now.fs.getAllPaths().includes("/await.txt"));
  assert.equal(lazy.execSync("cat /await.txt").stdout, now.execSync("cat /await.txt").stdout);
  await eagerFirst;
  // Before its await a write is observed exactly as on the eager shell (neither lists it yet), and
  // after it both see it.
  const eagerPending = now.writeFile("/visible.txt", "seen");
  const lazyPending = lazy.writeFile("/visible.txt", "seen");
  assert.equal(lazy.fs.getAllPaths().includes("/visible.txt"), now.fs.getAllPaths().includes("/visible.txt"));
  assert.equal(lazy.execSync("cat /visible.txt").stdout, now.execSync("cat /visible.txt").stdout);
  await Promise.all([pending, eagerPending, lazyPending]);
  assert.equal(lazy.execSync("cat /visible.txt").stdout, "seen");
  assert.equal(now.execSync("cat /visible.txt").stdout, "seen");
  lazy.fs.writeFileSync("/sync.txt", "synchronous");
  now.fs.writeFileSync("/sync.txt", "synchronous");
  await now.writeFile("/await.txt", "awaited");
  // An awaited write attaches and completes before it returns, so the later sync settle sees it.
  assert.notEqual(holderOf(lazy).instance, null, "the write attached");
  assert.equal(await lazy.readFile("/await.txt"), "awaited");
  assert.equal(await now.readFile("/await.txt"), "awaited");
  assert.deepEqual(lazy.fs.getAllPaths(), now.fs.getAllPaths());
  const listing = (shell, path) => shell.exec(`cat ${path}`).then((r) => r.stdout);
  assert.equal(await listing(lazy, "/sync.txt"), await listing(now, "/sync.txt"));
});

test("registerCommand attaches a deferred shell at the call; customCommands keep the eager attach", async () => {
  const lazy = new Bash();
  assert.equal(holderOf(lazy).instance, null);
  let calls = 0;
  lazy.registerCommand({ name: "lazy-cmd", execute: () => { calls++; return { stdout: "ran\n", stderr: "", exitCode: 0 }; } });
  assert.notEqual(holderOf(lazy).instance, null, "registration attached the shell it registers into");
  assert.equal(calls, 0, "registering runs nothing");
  assert.equal((await lazy.exec("lazy-cmd")).stdout, "ran\n");
  assert.equal(calls, 1);
  // A defineCommand custom command reaches the kernel through the constructor's own staging queue.
  const tool = defineCommand("lazy-tool", () => ({ stdout: "tool\n", stderr: "", exitCode: 0 }));
  const own = new Bash({ customCommands: [tool] });
  // `customCommands` is a classified option, so that shell keeps the eager attach.
  assert.equal(holderOf(own).deferred, false);
  assert.notEqual(holderOf(own).instance, null);
  assert.equal((await own.exec("lazy-tool")).stdout, "tool\n");
});

test("operations staged before the first need replay in their order", async () => {
  const lazy = new Bash();
  const holder = holderOf(lazy);
  // The constructor stages the restore-first setup; these two follow it and must replay after it.
  const order = [];
  holder.stage(() => order.push("first"));
  holder.stage(() => order.push("second"));
  assert.equal(holder.instance, null);
  assert.equal(holder.queue.length, 3);
  // A first `exec` bypasses execSync's capability refusal and triggers the attach.
  assert.deepEqual([(await lazy.exec("echo hi")).stdout, holder.instance === null], ["hi\n", false]);
  assert.deepEqual(order, ["first", "second"], "staged work replays in issue order");
  // The queue is consumed once: a second need neither replays it nor attaches again.
  assert.deepEqual(holder.queue, []);
  assert.equal(holder.attachNow(), holder.instance);
  assert.deepEqual(order, ["first", "second"]);
  // A staged function that throws keeps today's semantics: no instance, no stopped store, and the
  // failure surfaces at the need that triggered the attach.
  const failing = new Bash();
  const dead = holderOf(failing);
  dead.stage(() => { throw new Error("boom"); });
  await assert.rejects(async () => failing.exec("echo hi"), /boom/);
  assert.equal(dead.instance, null);
  // A registerCommand issued on an unattached shell is the other synchronous need: it attaches, then
  // the registration reaches the shell the attach created.
  const direct = new Bash();
  direct.registerCommand({ name: "direct-cmd", execute: () => ({ stdout: "D\n", stderr: "", exitCode: 0 }) });
  assert.notEqual(holderOf(direct).instance, null);
  assert.equal((await direct.exec("direct-cmd")).stdout, "D\n");
});

test("a compaction before any use instantiates nothing", async () => {
  const before = instanceCount();
  // A default shell creates its volume on the restore, so its own dispose is reachable only after a
  // first need; what matters is that a shell which was never used instantiates nothing on any entry.
  const lazy = new Bash();
  await lazy.compact();
  assert.equal(instanceCount(), before, "a compaction of an unused shell instantiates nothing");
  assert.equal(holderOf(lazy).instance, null);
  // A compaction on a used shell still instantiates: that is today's behaviour, unchanged.
  await lazy.exec("echo first");
  assert.equal(instanceCount(), before + 1);
  await lazy.compact();
  assert.equal(instanceCount(), before + 2, "a rebuild keeps its own fresh store");
});

test("ensure() attaches synchronously on a loaded module and returns the same instance", () => {
  const lazy = new Bash();
  const holder = holderOf(lazy);
  assert.equal(holder.instance, null);
  const first = holder.ensure();
  assert.notEqual(holder.instance, null, "ensure attached before yielding");
  assert.equal(holder.attachNow(), holder.instance);
  return first.then((inst) => assert.equal(inst, holder.instance));
});

test("the packaged entry keeps the deferral and a first exec still works", async () => {
  const shell = new PublicBash();
  assert.equal(bashState(shell).holder.instance, null);
  assert.deepEqual(await shell.exec("echo hi").then((r) => [r.stdout, r.exitCode]), ["hi\n", 0]);
});

test("a failed deferred attach rethrows the same error on every later need", async () => {
  const b = new PublicBash();
  const holder = bashState(b).holder;
  assert.equal(holder.instance, null);
  const boom = new Error("staged failure");
  holder.stage(() => { throw boom; });
  assert.throws(() => b.getEnv(), boom);
  assert.throws(() => b.getEnv(), boom);
  await assert.rejects(holder.ensure(), boom);
  assert.equal(holder.instance, null);
});

test("a falsy thrown value still makes a failed deferred attach sticky", async () => {
  const b = new PublicBash();
  const holder = bashState(b).holder;
  holder.stage(() => { throw 0; });
  assert.throws(() => b.getEnv(), (e) => e === 0);
  assert.throws(() => b.getEnv(), (e) => e === 0);
  await assert.rejects(holder.ensure(), (e) => e === 0);
  assert.equal(holder.instance, null);
});

test("a non-default shell sharing an unused default shell's volume instantiates at construction", () => {
  const a = new PublicBash();
  assert.equal(bashState(a).holder.instance, null);
  const b = new PublicBash({ fs: a.fs, isolation: "shared", cwd: "/tmp" });
  assert.notEqual(bashState(b).holder.instance, null);
  assert.equal(bashState(a).holder.instance, bashState(b).holder.instance);
});

test("a failing shared shell leaves the unused default shell it borrows from usable", async () => {
  const a = new PublicBash();
  assert.equal(bashState(a).holder.instance, null);
  // The second shell's own construction fails on the borrowed store, once that store is attached.
  const holder = bashState(a).holder;
  const attach = holder.attach.bind(holder);
  holder.attach = (mod) => {
    const inst = attach(mod);
    const create = inst.engine.Shell.create;
    inst.engine.Shell.create = () => { inst.engine.Shell.create = create; throw new Error("second shell fails"); };
    return inst;
  };
  assert.throws(() => new PublicBash({ fs: a.fs, isolation: "shared", cwd: "/tmp" }), /second shell fails/);
  assert.equal(bashState(a).holder.failed, undefined, "the default shell's store is not poisoned");
  assert.equal((await a.exec("echo still")).stdout, "still\n");
});

test("a compaction of a failed deferred shell reports its failure instead of skipping it", async () => {
  const b = new PublicBash();
  const boom = new Error("boom");
  bashState(b).holder.stage(() => { throw boom; });
  assert.throws(() => b.getEnv(), (e) => e === boom);
  await assert.rejects(b.compact(), (e) => e === boom);
});
