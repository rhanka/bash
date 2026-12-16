import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "../../host/index.js";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter: sentropic,
  casesDir: path("../cases/l9a2-s7-fix"),
  snapshotsDir: path("../cases/l9a2-s7-fix"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l9a2-s7-fix.json"),
});

const small = { "/work/a": "a", "/work/dir/c.txt": "abc", "/work/dir/z": "z" };

test("l9a2-s7-fix direct: dangling symlink root is a missing operand", async () => {
  const b = new Bash({ cwd: "/work", files: small });
  const r = await b.exec("ln -s missing broken; find broken a; echo \"s=$?\"");
  assert.deepEqual([r.exitCode, r.stdout], [0, "a\ns=1\n"]);
  assert.equal(r.stderr, "find: broken: No such file or directory\n");
});

test("l9a2-s7-fix direct: repeated malformed find stays inside the live budget", async () => {
  const b = new Bash({ cwd: "/work", files: small, executionLimits: { maxLiveBytes: 262144 } });
  const r = await b.exec("i=0; while [ $i -lt 3000 ]; do find . -unknown 2>/dev/null; i=$((i+1)); done; echo done");
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "done\n", ""]);
});

test("l9a2-s7-fix direct: repeated predicates are charged per evaluation", async () => {
  const script = "find . " + "-type f ".repeat(2000) + "; echo done";
  const tight = new Bash({ cwd: "/work", files: small, executionLimits: { maxWorkUnits: 8000 } });
  const limited = await tight.exec(script);
  assert.deepEqual([limited.exitCode, limited.stderr], [126, "bash: execution: aggregate work limit exceeded (8000)\n"]);
  const after = await tight.exec("find a; echo ok");
  assert.deepEqual([after.exitCode, after.stdout], [0, "a\nok\n"]);
  const control = await new Bash({ cwd: "/work", files: small, executionLimits: { maxWorkUnits: 8000 } }).exec("find . -type f; echo done");
  assert.deepEqual([control.exitCode, control.stdout], [0, "./a\n./dir/c.txt\n./dir/z\ndone\n"]);
});

test("l9a2-s7-fix direct: a reverse-ordered 20,000-entry listing is charged per step", async () => {
  const files = {};
  for (let i = 19999; i >= 0; i--) files["/work/dir/f" + String(i).padStart(5, "0")] = "";
  const tight = new Bash({ cwd: "/work", files, executionLimits: { maxWorkUnits: 200000 } });
  const limited = await tight.exec("find dir -maxdepth 1 | wc -l");
  assert.deepEqual([limited.exitCode, limited.stderr], [126, "bash: execution: aggregate work limit exceeded (200000)\n"]);
  const after = await tight.exec("find dir -maxdepth 0; echo ok");
  assert.deepEqual([after.exitCode, after.stdout], [0, "dir\nok\n"]);
  const wide = new Bash({ cwd: "/work", files, executionLimits: { maxWorkUnits: 50_000_000 } });
  const done = await wide.exec("find dir -maxdepth 1 | wc -l");
  assert.deepEqual([done.exitCode, done.stdout], [0, "20001\n"]);
});
