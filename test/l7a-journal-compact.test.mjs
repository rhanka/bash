// L7a gate 5 (spec 5.6): host checkpoints, the checkpoint refusal record, `bash.compact()` on a healthy
// shell and the journal rebuild after a trap.
import { test } from "node:test";
import assert from "node:assert/strict";
import { KernelPoisonedError } from "../host/index.js";
import { Bash, InMemoryFs, INTERNAL, bash, internal } from "./kt.mjs";

/** Hooks that count every call into each engine, and the trap-free spawns (fiber starts and fast paths). */
function observe() {
  const engines = [];
  const hooks = {
    onEngine(engine) {
      const rec = { engine, calls: 0, spawns: 0, drains: [] };
      engines.push(rec);
      for (const cls of ["Fiber", "Shell", "Vfs"]) {
        const proto = engine[cls].prototype;
        for (const n of Object.getOwnPropertyNames(proto)) {
          const f = proto[n];
          if (n === "constructor" || typeof f !== "function") continue;
          proto[n] = function (...args) {
            rec.calls++;
            const r = f.apply(this, args);
            if (n === "takeDirty") rec.drains.push(r.map((c) => [new TextDecoder().decode(c.path), c.removed]));
            return r;
          };
        }
        for (const n of ["spawn", "create", "execOneshot"]) {
          const f = engine[cls][n];
          if (typeof f !== "function") continue;
          engine[cls][n] = (...args) => {
            rec.calls++;
            if (n === "spawn" || n === "execOneshot") rec.spawns++;
            return f(...args);
          };
        }
      }
    },
  };
  return { engines, hooks };
}

for (const entry of ["exec", "execSync"]) {
  test(`a refused drain surfaces ENOSPC before ${entry} starts and the retry publishes it`, async () => {
    const { engines, hooks } = observe();
    const b = bash({ journal: true, files: { "/keep": "old" } }, hooks);
    assert.equal((await b.exec("__vfs refuse-dirty")).exitCode, 0);
    await b.fs.writeFile("/keep", "pending");
    const e = engines.at(-1);
    const spawns = e.spawns;
    const run = () => (entry === "exec" ? b.exec("echo retry") : b.execSync("echo retry"));
    await assert.rejects(async () => run(), (err) => err.code === "ENOSPC");
    assert.deepEqual(e.drains.at(-1), [["", false]], "the singleton refusal record");
    assert.equal(e.spawns, spawns, "zero execution entries");
    const r = await run();
    assert.deepEqual([r.exitCode, r.stdout], [0, "retry\n"]);
    assert.ok(e.drains.some((d) => d.some(([p, removed]) => p === "/keep" && !removed)));
    assert.deepEqual(e.drains.at(-1), [], "a clean drain after the return");
    await b.exec("__trap");
    await b.compact();
    assert.equal(await b.readFile("/keep"), "pending");
  });

  test(`a journaled shell recovers from a trap in ${entry} with zero calls into the poisoned store`, async () => {
    const { engines, hooks } = observe();
    const b = bash({ journal: true, cwd: "/tmp", env: { K: "V" } }, hooks);
    await b.writeFile("/keep.txt", "initial");
    assert.equal((await b.exec("__vfs ln -s /keep.txt /sym")).exitCode, 0);
    await b.fs.writeFile("/keep.txt", "last direct write");
    const r = entry === "exec" ? await b.exec("__trap") : b.execSync("__trap");
    assert.equal(r.fatal, true);
    const dead = engines.at(-1);
    const before = dead.calls;
    await b.compact();
    assert.equal(dead.calls, before, "zero calls into the poisoned instance");
    assert.equal(await b.readFile("/sym"), "last direct write");
    assert.equal(b.getEnv().K, "V");
    assert.equal(b.getCwd(), "/tmp");
    const ok = await b.exec("echo recovered");
    assert.deepEqual([ok.exitCode, ok.stdout], [0, "recovered\n"]);
  });
}

test("without journaling a poisoned shell cannot be compacted", async () => {
  const b = bash({});
  assert.equal((await b.exec("__trap")).fatal, true);
  await assert.rejects(b.compact(), KernelPoisonedError);
  assert.throws(() => new Bash({ journal: 1 }), { name: "TypeError", message: "journal must be a boolean" });
  await new Bash().compact();
});

test("compaction keeps the live state and gives the freed linear memory back", async () => {
  const memories = [];
  const { engines, hooks } = observe();
  const b = bash({ journal: true, customCommands: [{ name: "hi", execute: () => ({ stdout: "hi\n", stderr: "", exitCode: 0 }) }] },
    { ...hooks, inspect: (s) => memories.push(s.exports.memory) });
  await b.exec("mkdir -p /tmp/scratch /keep; echo data > /keep/f; __vfs ln -s /keep/f /keep/s; __vfs ln /keep/f /keep/h");
  const chunk = "z".repeat(1 << 20);
  for (let i = 0; i < 8; i++) await b.fs.writeFile(`/tmp/scratch/${i}`, chunk);
  await b.exec("__vfs rm -r /tmp/scratch");
  await b.exec("v=$(printf '%4194304s' x); unset v");
  const pre = memories.at(-1).buffer.byteLength;
  await b.compact();
  const post = memories.at(-1).buffer.byteLength;
  assert.ok(pre - post >= 4_194_304, `${pre} -> ${post}`);
  assert.ok(engines.at(-1).engine.usage().used <= 524_288n);
  assert.equal(await b.readFile("/keep/s"), "data\n");
  assert.equal((await b.exec("__vfs readlink /keep/s")).stdout, "/keep/f\n");
  const [f, h] = [await b.exec("__vfs stat /keep/f"), await b.exec("__vfs stat /keep/h")];
  assert.equal(f.stdout, h.stdout, "the hard-link group shares one identity");
  assert.equal(b.getCwd(), "/home/user");
  assert.equal((await b.exec("hi")).stdout, "hi\n");
});

for (const entry of ["exec", "execSync"]) {
  test(`shells sharing a journaled volume recover it once (${entry} trap)`, async () => {
    const { engines, hooks } = observe();
    const fs = new InMemoryFs({ "/keep.txt": "initial" }, { [INTERNAL]: { hooks: internal(hooks) } });
    const a = bash({ fs, isolation: "shared", journal: true, cwd: "/a", env: { K: "A" } }, hooks);
    const b = bash({ fs, isolation: "shared", journal: true, cwd: "/b", env: { K: "B" } }, hooks);
    assert.equal((await a.exec("echo ready")).exitCode, 0);
    assert.equal((await b.exec("echo ready")).exitCode, 0);
    await fs.writeFile("/keep.txt", "shared update");
    assert.equal((await a.exec("echo drained")).exitCode, 0);
    const r = entry === "exec" ? await b.exec("__trap") : b.execSync("__trap");
    assert.equal(r.fatal, true);
    const dead = engines.at(-1);
    const before = dead.calls;
    await b.compact();
    assert.equal(dead.calls, before);
    assert.equal(await b.readFile("/keep.txt"), "shared update");
    assert.equal(await fs.readFile("/keep.txt"), "shared update");
    assert.deepEqual([b.getCwd(), b.getEnv().K], ["/b", "B"]);
    await a.compact();
    assert.deepEqual([a.getCwd(), a.getEnv().K], ["/a", "A"]);
    await a.writeFile("/new.txt", "via a");
    assert.equal(await b.readFile("/new.txt"), "via a");
  });
}

test("journaling stays off the one-call setup, and the default takes it", async () => {
  const { createFacade } = await import("../host/core/facade.js");
  const { nodeLoader } = await import("../host/node/load.js");
  const { readFileSync } = await import("node:fs");
  const mod = new WebAssembly.Module(readFileSync(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url)));
  const { Bash: B } = createFacade({ ...nodeLoader, syncModule: () => mod, asyncModule: async () => mod, precompile: async () => {} });
  // `journal` is a classified option, so supplying it disqualifies the one call; the bare default
  // is the case the one call exists for.
  for (const [options, setup] of [[{}, "__restore_default"], [{ journal: true }, "configure"],
    [{ journal: false }, "configure"]]) {
    let seen;
    const b = new B({ ...options, [INTERNAL]: { inspect: (s) => { seen = s; } } });
    // The bare default is lazy (deferred instantiation): its one call runs at the first need.
    assert.equal((await b.exec("echo hi")).stdout, "hi\n");
    assert.deepEqual(seen.calls.filter((c) => c === "__restore_default" || c === "configure"), [setup],
      JSON.stringify(options));
  }
});
