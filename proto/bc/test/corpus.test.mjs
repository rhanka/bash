// The BC-1 gate of 7.2: every case gives the same result, streams and side effects, twice on `cur`,
// over the cumulative stage sets of 3.1. The trees of 3.7 are captured independently (point PT3 for
// the host mount, point PT14 for the in-kernel VFS).
import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { loadDir, STAGES } from "../tools/case.mjs";
import { CUMULATIVE, expectation, replay, runCase } from "../tools/run.mjs";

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

test("an unsupported case names the stage that implements it, and its contract is stage-relative (3.6)", () => {
  const unsupported = CASES.filter((c) => c.class === "unsupported");
  for (const c of unsupported) assert.ok(STAGES.includes(c.from), `${c.id}: from ${c.from}`);
  const by = new Map(CASES.map((c) => [c.id, c]));
  // The construct sits in stage A and is implemented by B: only a build of A rejects it.
  assert.equal(expectation(by.get("a/unsupported-cmdsub"), CUMULATIVE.A), "reject");
  assert.equal(expectation(by.get("a/unsupported-cmdsub"), CUMULATIVE.B), "equal");
  assert.equal(expectation(by.get("a/unsupported-case"), CUMULATIVE.B), "reject");
  assert.equal(expectation(by.get("a/unsupported-case"), CUMULATIVE.C), "equal");
  // P is not D: the cumulative set of C and P does not implement the parameter expansion of D either.
  assert.equal(expectation(by.get("c/unsupported-param-slice"), CUMULATIVE.P), "reject");
  assert.equal(expectation(by.get("c/unsupported-param-slice"), CUMULATIVE.D), "equal");
  // A case of a stage the build does not hold is outside its perimeter, not a rejection.
  const late = CASES.find((c) => c.class === "ok" && c.stage === "D");
  assert.equal(expectation(late, CUMULATIVE.B), "none");
  assert.equal(expectation(late, CUMULATIVE.D), "equal");
});

test("ids are unique, every case records streams and side effects, and none records the selector", () => {
  assert.equal(new Set(CASES.map((c) => c.id)).size, CASES.length);
  for (const c of CASES) {
    assert.ok(c.expect, `${c.id}: no expectation`);
    for (const k of ["out", "err", "exit", "vfs"]) assert.ok(k in c.expect, `${c.id}: no ${k}`);
    assert.ok(!JSON.stringify(c).includes("SENTROPIC_INTERP"), c.id);
  }
});

test("a host-mount case records its requests and the mount, a kernel case its own tree (PT3, PT14)", () => {
  const host = CASES.filter((c) => c.host);
  const kernel = CASES.filter((c) => !c.host);
  assert.ok(host.length >= 20, `${host.length} host cases`);
  // The kernel tree of a host-mounted root is the mount itself: `all-paths` answers `unsupported`.
  for (const c of host) assert.deepEqual(c.expect.vfs, { mount: "host" }, `${c.id}: not captured as a mount`);
  // A case without the fixture has no host tree at all, and its VFS is the kernel one.
  for (const c of kernel) assert.equal(c.expect.host, null, `${c.id}: a host tree without a fixture`);
  assert.ok(host.filter((c) => c.expect.hreq?.some((r) => r.k === "write-file")).length >= 2, "no host case writes a file");
  assert.ok(kernel.filter((c) => Object.keys(c.expect.vfs).length > 0).length >= 3, "no kernel case changes its tree");
  for (const c of kernel) assert.equal(c.expect.hreq, undefined, c.id);
});

test("a creation, a modification and a removal are effects on both trees (3.7)", async () => {
  const file = (b) => ({ k: "file", b });
  const removed = { k: "deleted" };
  // The kernel VFS seeds `files` above the default working directory; the fixture seeds the host mount.
  const kernel = (script, files) => ({ id: "b/effect", stage: "B", class: "ok", script, cwd: "/home/user", files });
  const host = (script, files) => ({ id: "b/effect", stage: "B", class: "ok", script, host: true, cwd: "/w", files });
  assert.deepEqual((await runCase(kernel("echo new > f"))).vfs, { "/home/user/f": file("new\n") });
  assert.deepEqual((await runCase(kernel("echo new > f", { "/home/user/f": "old" }))).vfs, { "/home/user/f": file("new\n") });
  assert.deepEqual((await runCase(kernel("rm /home/user/f", { "/home/user/f": "old" }))).vfs, { "/home/user/f": removed });
  assert.deepEqual((await runCase(host("echo new > f"))).host, { "/w/f": file("new\n") });
  assert.deepEqual((await runCase(host("echo new > f", { "/w/f": "old" }))).host, { "/w/f": file("new\n") });
  const gone = await runCase(host("rm f", { "/w/f": "old" }));
  assert.deepEqual(gone.host, { "/w/f": removed });
  assert.deepEqual(gone.hreq.map((r) => [r.k, r.path]), [["remove", "/w/f"]]);
  // A setup entry the case leaves alone is still no effect of the case.
  assert.deepEqual((await runCase(kernel("echo x > f", { "/home/user/keep": "k" }))).vfs, { "/home/user/f": file("x\n") });
});

test("every limit of 3.5 is named, and none is left unknown", () => {
  const named = new Set(CASES.map((c) => c.expect.limit).filter(Boolean));
  assert.deepEqual([...named].sort(), ["maxCommandCount", "maxLiveBytes", "maxLoopIterations", "maxOutputSize", "maxStringLength"]);
  for (const c of CASES) if (c.expect.exit === 126) assert.ok(c.expect.limit, `${c.id}: a limit result without its name`);
});

test("every stage set replays cumulatively, twice, with the same streams and side effects", async () => {
  for (const stage of STAGES) {
    const { cases, failures } = await replay({ stage });
    assert.deepEqual(failures, [], stage);
    const expected = CASES.filter((c) => c.class === "unsupported" || CUMULATIVE[stage].includes(c.stage));
    assert.equal(cases.length, expected.length, stage);
  }
});

test("every case gives the same result, streams and side effects, twice on cur", async () => {
  const { cases, failures } = await replay();
  assert.deepEqual(failures, []);
  assert.equal(cases.length, CASES.length);
});
