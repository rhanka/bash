import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "../../host/index.js";
import { filterTraceEvent } from "../../harness/parity/run.mjs";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter: sentropic,
  casesDir: path("../cases/l9a2-s9"),
  snapshotsDir: path("../cases/l9a2-s9"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l9a2-s9.json"),
});

test("l9a2-s9 direct: -delete removes each visit once and keeps a removal failure", async () => {
  const files = { "/work/d/x": "x", "/work/d/y": "y", "/work/keep/k": "k" };
  const b = new Bash({ cwd: "/work", files });
  assert.equal((await b.exec("find d -name x -delete -o -delete")).exitCode, 0);
  assert.equal((await b.exec("find . -printf '%p\\n'")).stdout, ".\n./keep\n./keep/k\n");
  assert.equal((await b.exec("find keep -mindepth 1 -type d -delete; echo rc=$?")).stdout, "rc=0\n");
  const failed = await b.exec("find keep -maxdepth 0 -delete; echo rc=$?");
  assert.equal(failed.stdout, "rc=1\n");
  assert.equal(failed.stderr, "find: cannot delete 'keep': ENOTEMPTY: directory not empty, rm '/work/keep'\n");
  assert.equal((await b.exec("find keep -delete; echo rc=$?")).stdout, "rc=0\n");
  assert.equal((await b.exec("find . -printf '%p\\n'")).stdout, ".\n");
});

test("l9a2-s9 direct: an aborted -delete leaves the tree untouched", async () => {
  const b = new Bash({ cwd: "/work", files: { "/work/d/x": "x", "/work/d/y": "y" } });
  const aborted = await b.exec("find d -delete", { timeoutMs: 0 });
  assert.equal(aborted.exitCode, 124);
  assert.equal(aborted.stdout, "");
  assert.equal(aborted.stderr, "bash: execution aborted\n");
  assert.equal((await b.exec("find . -printf '%p\\n'")).stdout, ".\n./d\n./d/x\n./d/y\n");
  assert.equal((await b.exec("find d -delete; echo rc=$?")).stdout, "rc=0\n");
  assert.equal((await b.exec("find . -printf '%p\\n'")).stdout, ".\n");
});

test("l9a2-s9 direct: a reached format width stops the invocation with status 126", async () => {
  const files = { "/work/a.txt": "abc", "/work/d/x": "x" };
  const b = new Bash({ cwd: "/work", files });
  const width = await b.exec("find . -printf 'x%10485770p'; echo rc=$?");
  assert.equal(width.exitCode, 126);
  assert.equal(width.stdout, "");
  assert.equal(width.stderr, "bash: format width limit exceeded (10485760 bytes)\n");
  assert.equal((await b.exec("find . -printf '%.10485770p'")).stderr, "bash: format precision limit exceeded (10485760 bytes)\n");
  const dormant = await b.exec("find . -name zzz -printf '%10485770p'; echo rc=$?");
  assert.equal(dormant.exitCode, 0);
  assert.equal(dormant.stdout, "rc=0\n");
  const deleted = await b.exec("mkdir -p e; find e -delete -printf 'x%10485770p'; echo rc=$?");
  assert.equal(deleted.exitCode, 126);
  assert.equal((await b.exec("find . -printf '%p\\n'")).stdout, ".\n./a.txt\n./d\n./d/x\n");
});

test("l9a2-s9 direct: the -printf time fields follow a fixed mtime and the %T@ fraction", async () => {
  const b = new Bash({ cwd: "/work", files: { "/work/f": "f" } });
  assert.equal((await b.exec("touch -d '2020-01-02 03:04:05.250' f; echo rc=$?")).stdout, "rc=0\n");
  assert.equal((await b.exec("find f -printf '%t\\n'")).stdout, "Thu Jan  2 03:04:05 2020\n");
  assert.equal((await b.exec("find f -printf '%TY-%Tm-%Td %TH:%TM:%TS %TF %TT\\n'")).stdout, "2020-01-02 03:04:05 2020-01-02 03:04:05\n");
  assert.ok((await b.exec("find f -printf '%T@\\n'")).stdout.endsWith(".25\n"));
  assert.equal((await b.exec("touch -d '1999-07-08 09:10:11.005' g; find g -printf '%T@\\n'")).stdout.endsWith(".005\n"), true);
  assert.equal(/^[0-9]+\n$/.test((await b.exec("touch -d '2020-12-31 23:59:59' h; find h -printf '%T@\\n'")).stdout), true);
});

test("l9a2-s9 direct: -delete keeps the post-order and the format results in the trace", async () => {
  const events = [];
  const files = { "/work/tree/a.txt": "a", "/work/tree/sub/b.txt": "b" };
  const b = new Bash({ cwd: "/work", files, trace: (ev) => events.push(ev) });
  const r = await b.exec("find tree -delete -printf '%p\\n'");
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, "tree/a.txt\ntree/sub/b.txt\ntree/sub\ntree\n");
  const searched = events.filter((ev) => filterTraceEvent(ev).name === "searchPath");
  assert.deepEqual({ ...filterTraceEvent(searched[0]).details }, { path: "tree", resultsFound: 8 });
  assert.equal((await b.exec("find tree; echo rc=$?")).stdout, "rc=1\n");
});
