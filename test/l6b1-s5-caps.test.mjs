import { test } from "node:test";
import assert from "node:assert/strict";
import { Bash, MountableFs } from "../host/index.js";
import { internal as ktinternal } from "./kt.mjs";

const ktBash = (options = {}, hooks = {}) => ktinternal({ coverage: { hit: () => {} }, ...hooks }).Bash(options);

// L6b-1 S5 caps (spec 7.4): the S-L6b1-2 row (V31) and the ungranted-host listing rule.
// Each probe also asserts the instance stays reusable (alive check).
async function probed(options, script, hooks) {
  const calls = [];
  const b = ktBash(options, { onHostCall: (req) => calls.push(req.tag), ...hooks });
  const r = await b.exec(script);
  const alive = await b.exec("echo alive");
  assert.equal(alive.stdout, "alive\n");
  return { r, calls };
}

test("S5 caps: compgen -W candidate count fires maxArrayElements (V31)", async () => {
  const { r } = await probed(
    { executionLimits: { maxArrayElements: 2 } },
    "compgen -W 'a b c d'; echo unreachable",
    {},
  );
  assert.deepEqual(
    { exitCode: r.exitCode, limitName: r.limitName, stdout: r.stdout, stderr: r.stderr },
    {
      exitCode: 126,
      limitName: "maxArrayElements",
      stdout: "",
      stderr: "bash: compgen: array element limit exceeded (2)\n",
    },
  );
});

test("S5 caps: compgen -f over a fixture directory fires at the same cap (case 53 compgen half)", async () => {
  const { r } = await probed(
    { executionLimits: { maxArrayElements: 2 }, files: { "/w/a": "1", "/w/b": "2", "/w/c": "3", "/w/d": "4" } },
    "compgen -f -- /w/; echo unreachable",
    {},
  );
  assert.deepEqual(
    { exitCode: r.exitCode, limitName: r.limitName, stdout: r.stdout, stderr: r.stderr },
    {
      exitCode: 126,
      limitName: "maxArrayElements",
      stdout: "",
      stderr: "bash: compgen: array element limit exceeded (2)\n",
    },
  );
});

test("S5 caps: compgen -f on an ungranted host mount emits zero host requests", async () => {
  const fs = new MountableFs();
  fs.mount("/m", { readDir: async () => [{ name: "secret.txt", kind: "file" }] });
  const { r, calls } = await probed({ cwd: "/m", fs }, "compgen -f -- ''; echo rc:$?");
  assert.equal(r.stdout, "rc:1\n");
  assert.equal(r.stderr, "");
  assert.deepEqual(calls, []);
});

test("S5 caps: granted host mount listing still works through the same probe", async () => {
  const fs = new MountableFs();
  fs.mount("/m", { readDir: async () => [{ name: "secret.txt", kind: "file" }] });
  const { r } = await probed(
    { cwd: "/m", fs, grants: { hostFs: true, hostPaths: ["/m"] } },
    "compgen -f -- ''; echo rc:$?",
    {},
  );
  assert.equal(r.stdout, "secret.txt\nrc:0\n");
});
