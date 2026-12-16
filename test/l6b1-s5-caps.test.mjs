import { test } from "node:test";
import assert from "node:assert/strict";
import { InMemoryFs, MountableFs } from "../host/index.js";
import { bash as ktBash } from "./kt.mjs";

// L6b-1 S5 caps (spec 7.4): the S-L6b1-2 row (V103). Each probe asserts the instance stays
// reusable afterwards (alive check) and records the engine limit name through onEngine.
async function probed(options, script, configureEngine) {
  const last = {};
  const calls = [];
  const hooks = {
    onEngine(engine) {
      configureEngine?.(engine);
      const { Fiber } = engine;
      for (const name of ["run", "resume"]) {
        const original = Fiber.prototype[name];
        Fiber.prototype[name] = function (...args) {
          const result = original.apply(this, args);
          if (result.tag === "done") Object.assign(last, { status: result.val.status, limit: result.val.limitName });
          return result;
        };
      }
    },
    onHostCall: (req) => calls.push(req.tag),
  };
  const b = ktBash(options, hooks);
  const r = await b.exec(script);
  const lim = last.limit;
  const alive = await b.exec("echo alive");
  assert.equal(alive.stdout, "alive\n");
  return { r, lim, calls };
}

test("S5 caps: compgen -W candidate count fires maxArrayElements (V103)", async () => {
  const { r, lim } = await probed({ executionLimits: { maxArrayElements: 2 } }, "compgen -W 'a b c d'; echo unreachable");
  assert.deepEqual(
    { exitCode: r.exitCode, stdout: r.stdout, stderr: r.stderr },
    { exitCode: 126, stdout: "", stderr: "bash: compgen: array element limit exceeded (2)\n" },
  );
  assert.equal(lim, "maxArrayElements");
});

test("S5 caps: compgen -f over a fixture directory fires at the same cap (case 53 compgen half)", async () => {
  const { r, lim } = await probed(
    { executionLimits: { maxArrayElements: 5 }, files: { "/w/a": "1", "/w/b": "2", "/w/c": "3", "/w/d": "4", "/w/e": "5", "/w/f": "6" } },
    "compgen -f -- /w/; echo unreachable",
  );
  assert.deepEqual(
    { exitCode: r.exitCode, stdout: r.stdout, stderr: r.stderr },
    { exitCode: 126, stdout: "", stderr: "bash: compgen: array element limit exceeded (5)\n" },
  );
  assert.equal(lim, "maxArrayElements");
});

test("S5 caps: compgen -f on an ungranted host mount emits zero host requests", async () => {
  const hostFs = new InMemoryFs({ "/secret.txt": "s" });
  const fs = new MountableFs({ mounts: [{ mountPoint: "/m", filesystem: hostFs }] });
  const { r, calls } = await probed({ cwd: "/m", fs }, "compgen -f -- /m/", ({ Shell }) => {
    const create = Shell.create;
    Shell.create = (vfs, config) => create.call(Shell, vfs, {
      ...config,
      grants: { ...config.grants, hostFs: false },
    });
  });
  assert.equal(r.stdout, "");
  assert.equal(r.stderr, "");
  assert.equal(r.exitCode, 1);
  assert.deepEqual(calls, []);
});

test("S5 caps: granted host mount listing works through the suspension probe", async () => {
  const hostFs = new InMemoryFs({ "/secret.txt": "s" });
  const fs = new MountableFs({ mounts: [{ mountPoint: "/m", filesystem: hostFs }] });
  const { r } = await probed({ cwd: "/m", fs }, "compgen -f -- ''; echo rc:$?");
  assert.equal(r.stdout, "secret.txt\nrc:0\n");
  assert.equal(r.stderr, "");
});
