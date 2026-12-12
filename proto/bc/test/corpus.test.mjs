// The BC-1 gate of 7.2: every case gives the same result, streams and side effects, twice on `cur`.
import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { loadDir, STAGES } from "../tools/case.mjs";
import { replay } from "../tools/run.mjs";

const CASES = loadDir(fileURLToPath(new URL("../corpus/hand/", import.meta.url)));

test("each stage holds at least 40 cases, of which at least 20% are class err", () => {
  for (const stage of STAGES) {
    const set = CASES.filter((c) => c.stage === stage && c.class !== "unsupported");
    const errs = set.filter((c) => c.class === "err");
    assert.ok(set.length >= 40, `${stage}: ${set.length} cases`);
    assert.ok(errs.length * 5 >= set.length, `${stage}: ${errs.length} of ${set.length} err`);
  }
  assert.equal(CASES.filter((c) => c.class === "unsupported").length, 40);
});

test("ids are unique, every case records streams and side effects, and none records the selector", () => {
  assert.equal(new Set(CASES.map((c) => c.id)).size, CASES.length);
  for (const c of CASES) {
    assert.ok(c.expect, `${c.id}: no expectation`);
    for (const k of ["out", "err", "exit", "vfs"]) assert.ok(k in c.expect, `${c.id}: no ${k}`);
    assert.ok(!JSON.stringify(c).includes("SENTROPIC_INTERP"), c.id);
  }
});

test("a host-mount case records its requests, a kernel case its tree (point PT3)", () => {
  const mounted = CASES.filter((c) => c.host && c.expect.hreq?.some((r) => r.k === "write-file"));
  assert.ok(mounted.length >= 2, `${mounted.length} host cases write a file`);
  for (const c of mounted) assert.ok(c.expect.host, c.id);
  const kernel = CASES.filter((c) => !c.host && Object.keys(c.expect.vfs).length > 0);
  assert.ok(kernel.length >= 5, `${kernel.length} kernel cases change the tree`);
  for (const c of kernel) assert.equal(c.expect.hreq, undefined, c.id);
});

test("every case gives the same result, streams and side effects, twice on cur", async () => {
  const { cases, failures } = await replay();
  assert.deepEqual(failures, []);
  assert.equal(cases.length, CASES.length);
});
