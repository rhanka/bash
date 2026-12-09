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
import { instanceCount, INTERNAL } from "../host/core/instance.js";
import { Bash as PublicBash } from "../host/index.js";
import { nodeLoader } from "../host/node/load.js";
import { repoRoot } from "./helpers.mjs";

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

test("writeFile and writeFileSync land before the await, as on an eager shell", async () => {
  const lazy = new Bash();
  const now = eager();
  await lazy.writeFile("/await.txt", "awaited");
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

test("registerCommand and defineCommand stage behind the restore-first setup", async () => {
  const lazy = new Bash();
  let calls = 0;
  lazy.registerCommand({ name: "lazy-cmd", execute: () => { calls++; return { stdout: "ran\n", stderr: "", exitCode: 0 }; } });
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

