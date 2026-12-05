// L7a gate 5 (spec 5.6): host checkpoints, the checkpoint refusal record, `bash.compact()` on a healthy
// shell and the journal rebuild after a trap.
import { test } from "node:test";
import assert from "node:assert/strict";
import { KernelPoisonedError } from "../host/index.js";
import { Bash, bash } from "./kt.mjs";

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

