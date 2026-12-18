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
  casesDir: path("../cases/l9a2-s8"),
  snapshotsDir: path("../cases/l9a2-s8"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l9a2-s8.json"),
});

test("l9a2-s8 direct: -mtime day boundaries against the virtual clock", async () => {
  const b = new Bash({ cwd: "/work", files: { "/work/a": "a" } });
  const setup = await b.exec("touch -d @0 f0; touch -d @-86400 f1; touch -d @-86399 f0b; touch -d @86400 ffut; echo rc=$?");
  assert.equal(setup.stdout, "rc=0\n");
  assert.equal((await b.exec("find f1 -mtime 1")).stdout, "f1\n");
  assert.equal((await b.exec("find f1 -mtime +1")).stdout, "f1\n");
  assert.equal((await b.exec("find f1 -mtime +2")).stdout, "");
  assert.equal((await b.exec("find f1 -mtime -2")).stdout, "f1\n");
  assert.equal((await b.exec("find f1 -mtime -1")).stdout, "");
  assert.equal((await b.exec("find f0 -mtime 0")).stdout, "f0\n");
  assert.equal((await b.exec("find f0 -mtime +0")).stdout, "f0\n");
  assert.equal((await b.exec("find f0 -mtime -0")).stdout, "");
  assert.equal((await b.exec("find f0b -mtime 0")).stdout, "f0b\n");
  assert.equal((await b.exec("find f0b -mtime 1")).stdout, "");
  assert.equal((await b.exec("find ffut -mtime -0")).stdout, "ffut\n");
  assert.equal((await b.exec("find ffut -mtime 0")).stdout, "");
  assert.equal((await b.exec("find ffut -mtime -1")).stdout, "ffut\n");
});

test("l9a2-s8 direct: prune trace tuple and resultsFound", async () => {
  const events = [];
  const files = {
    "/work/.d/h": "h",
    "/work/B.txt": "xyz",
    "/work/a": "a",
    "/work/dir/c.txt": "abc",
    "/work/dir/sub/z": "",
    "/work/run": "echo x",
  };
  const b = new Bash({ cwd: "/work", files, trace: (ev) => events.push(ev) });
  await b.exec("ln -s dir link");
  events.length = 0;
  const r = await b.exec("find . -name dir -prune -o -print");
  assert.equal(r.stdout, ".\n./.d\n./.d/h\n./B.txt\n./a\n./link\n./run\n");
  assert.equal(events.length, 2);
  const d = filterTraceEvent(events[0]).details;
  assert.deepEqual(
    [d.readdirCalls, d.statCalls, d.evalCalls, d.nodeCount, d.batchCount, d.earlyPrunes],
    [2, 1, 15, 8, 3, 1],
  );
  assert.deepEqual({ ...filterTraceEvent(events[1]).details }, { path: ".", resultsFound: 7 });
});
