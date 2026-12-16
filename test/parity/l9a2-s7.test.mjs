import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "../../host/index.js";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter: sentropic,
  casesDir: path("../cases/l9a2-s7"),
  snapshotsDir: path("../cases/l9a2-s7"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l9a2-s7.json"),
});

test("l9a2-s7 direct: roots, display paths and the implicit print", async () => {
  const files = { "/work/a": "a", "/work/dir/c.txt": "abc", "/work/dir/sub/z": "" };
  const b = new Bash({ cwd: "/work", files });
  const dot = await b.exec("find");
  assert.deepEqual([dot.exitCode, dot.stderr], [0, ""]);
  assert.equal(dot.stdout, ".\n./a\n./dir\n./dir/c.txt\n./dir/sub\n./dir/sub/z\n");

  const one = await new Bash({ cwd: "/work", files }).exec("find dir//");
  assert.equal(one.stdout, "dir/\ndir//c.txt\ndir//sub\ndir//sub/z\n");

  const two = await new Bash({ cwd: "/work", files }).exec("find dir missing -maxdepth 0; echo \"r=$?\"");
  assert.deepEqual([two.exitCode, two.stdout], [0, "dir\nr=1\n"]);
  assert.equal(two.stderr, "find: missing: No such file or directory\n");

  const empty = await new Bash({ cwd: "/work", files }).exec('find ""');
  assert.deepEqual([empty.exitCode, empty.stderr], [0, ""]);
  assert.equal(empty.stdout, "\n/a\n/dir\n/dir/c.txt\n/dir/sub\n/dir/sub/z\n");

  const depth = await new Bash({ cwd: "/work", files }).exec("find . -depth");
  assert.equal(depth.stdout, "./a\n./dir/c.txt\n./dir/sub/z\n./dir/sub\n./dir\n.\n");

  const nul = await new Bash({ cwd: "/work", files }).exec("find . -maxdepth 1 -print0 -print");
  assert.equal(nul.stdout, ".\0.\n./a\0./a\n./dir\0./dir\n");
});
