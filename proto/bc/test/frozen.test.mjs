// The replay classification of 3.7: the committed cases of `l2` to `l5` and the 120 frozen ids, read
// against the expectation committed with each case — the snapshot the parity oracle recorded, never a
// fresh run of today's core — on `cur` and, when one is built, on a feature build of 4.2 through the
// internal kernel option (the mechanism of `test/kt.mjs`); a rejection of 3.6 is read at the boundary its
// stage places, and today's core on the truncated case is the expectation there (3.7, Expected results).
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { adapter, boundaryOf, breachOf, classify, frozen, replayIds, statements, tally } from "../tools/frozen.mjs";
import { filterTraceEvent, runCase as parityCase } from "../../../harness/parity/run.mjs";
import { kernelOf, runCase } from "../tools/run.mjs";

const KERNEL_TEST = fileURLToPath(new URL("../../../dist/test/js/kernel-test/kernel-test.core.wasm", import.meta.url));
const STATUSES = ["pass", "fail", "unsupported", "defect"];
/** The reason `breachOf` gives when a rejection of 3.6 came with something of its own. */
const came = (with_) => `the rejection of 3.6 came with ${with_}`;
/** A build that ended with the contract of 3.6: what its rejected step did, and the steps before it. */
const ended = (reject, done = []) => ({ rejected: true, reject, done });

test("the committed cases of l2 to l5 classify against their committed expectation", async () => {
  const results = await classify({});
  assert.ok(results.length >= 200, `${results.length} cases`);
  const counts = tally(results);
  assert.equal(counts.divergent, undefined, JSON.stringify(results.filter((r) => r.status === "divergent"), null, 1));
  // `cur` never ends an exec with the contract of 3.6, so it never classifies as `unsupported`.
  assert.equal(counts.unsupported, undefined, "cur rejects a construct of the corpus");
  // A snapshot comparison that never bites would pass everything: cur diverges from bash where the
  // divergence rows of `test/parity` say it does, and that is what a committed expectation shows.
  assert.ok(counts.pass >= 150, `${counts.pass} pass of ${results.length}`);
  assert.ok(counts.fail >= 20, `${counts.fail} fail of ${results.length}`);
  for (const r of results.filter((x) => x.status === "fail")) assert.match(r.reason, /^(steps|fs|coverage|trace)\[/, r.id);
  // A case the harness cannot even create stops the same way on both sides and is no build reading.
  for (const r of results.filter((x) => x.status === "defect")) assert.match(r.reason, /^(step -1: |engine-defect at step )/, r.id);
});

test("a case whose committed expectation is bash's output fails, one that matches passes", async () => {
  const by = new Map((await classify({ ids: ["l2/command-word-nosplit", "l5/68a-div-case-quoting"] })).map((r) => [r.id, r]));
  assert.equal(by.get("l2/command-word-nosplit").status, "pass");
  // V24: the snapshot holds bash's `mixed`, cur prints `no-mixed`. A fresh `cur` run compared with
  // itself would hide it.
  const v24 = by.get("l5/68a-div-case-quoting");
  assert.equal(v24.status, "fail");
  assert.match(v24.reason, /^steps\[0\]\.stdout: first difference/);
});

test("the boundary of a rejection is the first statement the stage of the build does not hold", () => {
  // Top-level statements, with the separators of the script outside the offsets.
  assert.deepEqual(statements("echo a; echo b"), [{ start: 0, end: 6 }, { start: 8, end: 14 }]);
  assert.deepEqual(statements("x=$(a; b); echo c").length, 2); // a `;` inside `$( )` is no boundary
  assert.deepEqual(statements("echo 'a; b'; echo c").length, 2); // nor is one inside a quote
  // A quote holds the quotes of the expansion it holds, and `$'...'` reads its escapes: splitting inside
  // them would hand today's core a statement it cannot parse.
  const split = (s) => statements(s).map(({ start, end }) => s.slice(start, end));
  assert.deepEqual(split('echo "$(printf "a; b")"; echo c'), ['echo "$(printf "a; b")"', "echo c"]);
  assert.deepEqual(split("echo $'a; b'; echo c"), ["echo $'a; b'", "echo c"]);
  assert.deepEqual(split("echo $'\\''; echo c"), ["echo $'\\''", "echo c"]);
  assert.equal(statements('echo "$(printf "a; b"'), null); // an expansion it cannot close is no boundary
  // A here-document, a compound word and a `;;` hold statements of their own: the script reads as one.
  for (const s of ["cat <<EOF\nx\nEOF", "if true; then echo a; fi", "case x in x) echo a;; esac", "echo }"]) {
    assert.equal(statements(s), null, s);
  }
  // `>&2` is a stage B construct, so a stage A build stops at the second statement and runs the first.
  assert.deepEqual(boundaryOf("echo hi; echo x >&2", "A"), { at: 1, prefix: "echo hi" });
  // An `&&` list is one statement: 4.4 compiles a top-level statement before it runs it, so a rejection of
  // the list runs no command of it, and `echo hi` is not a statement that precedes the boundary.
  assert.deepEqual(split("echo hi && echo x >&2"), ["echo hi && echo x >&2"]);
  assert.deepEqual(boundaryOf("echo hi && echo x >&2", "A"), { at: 0, prefix: "" });
  assert.equal(boundaryOf("echo hi", "A"), null); // the whole script stays inside stage A
  // `l4/cmd-subst-basics`: the first statement is a command substitution, so nothing precedes it.
  assert.deepEqual(boundaryOf("x=$(printf a); echo \"[$x]\"", "A"), { at: 0, prefix: "" });
});

test("a rejection of 3.6 is `unsupported` only at the boundary of its stage", async () => {
  const obj = (script) => ({ capture: { fs: true }, steps: [{ script }] });
  // The committed step is no longer a prefix source: a prefix of it does not prove its statements ran.
  const snap = { steps: [{ stdout: "hi\nx\n" }] };
  const two = "echo hi; echo 'sh2: unsupported' >&2; exit 2";
  // What the statement before the boundary prints, and nothing else, is the rejected step's output.
  assert.equal(await breachOf(ended({ at: 0, stdout: "hi\n", diff: {} }), obj(two), snap, "A"), undefined);
  // Output past the boundary was never reached, and output short of it means the build skipped a
  // statement it holds: both are the build's, and neither is an `unsupported`.
  for (const out of ["hi\nx\n", "hi\nzz\n", ""]) {
    const why = `standard output ${JSON.stringify(out)} where the statements before the boundary print ${JSON.stringify("hi\n")}`;
    assert.equal(await breachOf(ended({ at: 0, stdout: out, diff: {} }), obj(two), snap, "A"), came(why), out);
  }
  // A rejection whose boundary cannot be established is never verified: no declared stage, a script that
  // stays inside the stage of the build, a script that is not text.
  assert.match(await breachOf(ended({ at: 0, stdout: "", diff: {} }), obj(two), snap), /declares no stage/);
  assert.match(await breachOf(ended({ at: 0, stdout: "", diff: {} }), obj("echo hi"), snap, "B"), /stays inside stage B/);
  const binary = { capture: { fs: true }, steps: [{ script: { base64: "ZWNobyBoaQ==" } }] };
  assert.match(await breachOf(ended({ at: 0, stdout: "", diff: {} }), binary, snap, "A"), /is not text/);
  // The tree is read at the boundary too: `touch` stays inside stage A, so its entry is the prefix's.
  const file = { kind: "file", mode: 420, content: { base64: "" } };
  const touch = "touch f; echo 'sh2: unsupported' >&2; exit 2";
  assert.equal(await breachOf(ended({ at: 0, stdout: "", diff: { "/home/user/f": file } }), obj(touch), snap, "A"), undefined);
  // A snapshot that declares no tree says nothing about the filesystem, and today's core on the truncated
  // script says it instead: an entry the boundary does not produce is the build's own.
  const last = (why) => assert.match(why, /^the rejection of 3\.6 came with fs\[/);
  last(await breachOf(ended({ at: 0, stdout: "", diff: { "/home/user/g": file } }), obj(touch), snap, "A"));
  last(await breachOf(ended({ at: 0, stdout: "", diff: { "/home/user/f": file } }), obj("echo 'sh2: unsupported' >&2; exit 2"), snap, "A"));
});

test("the adapter records the rejection of 3.6 with what its statement emitted and changed", async () => {
  // Today's core answers the reserved selector of 4.2 by running the script, so a script of the case
  // protocol can play a build that ends with the contract of 3.6; `cur` never sets the selector.
  const play = async (script) => {
    const ad = adapter({ engine: "sh2" });
    const r = await parityCase(ad, { capture: { fs: true }, steps: [{ script }] });
    assert.equal(r.outcome, "defect", script); // the run stops at the rejected step, never a result
    assert.equal(ad.rejected, true, script);
    return ad;
  };
  const quiet = await play("echo 'sh2: unsupported' >&2; exit 2");
  assert.deepEqual([quiet.reject.at, quiet.reject.stdout, Object.entries(quiet.reject.diff)], [0, "", []]);
  const obj = { capture: { fs: true }, steps: [{ script: "echo hi; echo 'sh2: unsupported' >&2; exit 2" }] };
  // End to end: the output of the statement before the boundary, and a build that adds to it.
  assert.equal(await breachOf(await play(obj.steps[0].script), obj, { steps: [{ stdout: "" }] }, "A"), undefined);
  const wrote = await play("printf x > f; echo 'sh2: unsupported' >&2; exit 2");
  assert.deepEqual(Object.keys(wrote.reject.diff), ["/home/user/f"]);
});

test("a build hands its trace and its coverage to the harness once per step", async (t) => {
  // Both buffers are drained by the wrapper of `exec`, which `runCase` then drains again after every step:
  // a build that dealt the whole buffer would hand the events of a step to the results of a later one, and
  // a build that dealt nothing would hand none at all. The coverage is emitted by every build; the trace
  // needs the test command, so this half skips until `dist/test/js/kernel-test` is built.
  const kernel = existsSync(KERNEL_TEST) ? await kernelOf(KERNEL_TEST) : undefined;
  const ad = adapter({ engine: "sh2", kernel });
  const steps = [{ script: "__trace flood 1" }, { script: "__trace flood 2" }];
  const r = await parityCase(ad, { capture: { trace: true, coverage: true }, steps });
  assert.equal(r.outcome, "ok");
  assert.deepEqual(r.result.coverage, ad.coverage);
  assert.ok(ad.coverage.length > 3, `${ad.coverage.length} coverage ids`);
  if (kernel === undefined) return t.diagnostic("dist/test/js/kernel-test is not built: no trace event to deal");
  // The build deals the events raw and `runCase` masks what it drains, once: the result is the masked
  // buffer, and a second masking of an already masked event would find no finite time key.
  assert.equal(JSON.stringify(r.result.trace), JSON.stringify(ad.trace.map(filterTraceEvent)));
  assert.equal(ad.trace.length, 3);
});

test("a time-bearing trace event is masked once, and an unreadable one is no crash", async (t) => {
  // The summary of `__trace find` carries numeric `readdirTimeMs`, `statTimeMs`, `evalTimeMs`,
  // `batchTimeMs` and `otherTimeMs` (`kernel/src/fiber.rs`): a build that handed the harness an event it
  // had already masked would fail that masking, and the case would read as a defect instead of a result.
  if (!existsSync(KERNEL_TEST)) return t.skip("dist/test/js/kernel-test is not built");
  const kernel = await kernelOf(KERNEL_TEST);
  const find = "__trace find /dir/ 4 2 1 3 5 1 0";
  const ad = adapter({ engine: "sh2", kernel });
  const r = await parityCase(ad, { capture: { trace: true }, steps: [{ script: find }] });
  assert.equal(r.outcome, "ok");
  const times = ["readdirTimeMs", "statTimeMs", "evalTimeMs", "batchTimeMs", "otherTimeMs"];
  assert.deepEqual(ad.trace.map((ev) => [ev.category, ev.name]), [["find", "summary"], ["find", "searchPath"]]);
  for (const k of times) assert.ok(Number.isFinite(ad.trace[0].details[k]), k); // raw, as the kernel emits it
  const masked = r.result.trace[0].details;
  for (const k of times) assert.equal(masked[k], null, k);
  assert.deepEqual([masked.readdirCalls, masked.statCalls, masked.evalCalls, masked.nodeCount], [2, 1, 3, 5]);
  assert.deepEqual({ ...r.result.trace[1].details }, { path: "/dir", resultsFound: 4 });
  // A time key the harness cannot read is a breach of the build, never a throw out of a classification.
  const obj = { capture: { trace: true }, steps: [{ script: "echo hi >&2; echo 'sh2: unsupported' >&2; exit 2" }] };
  const raw = { category: "find", name: "summary", details: { evalTimeMs: "fast" } };
  const why = await breachOf({ ...ended({ at: 0, stdout: "", diff: {} }), trace: [raw] }, obj, { steps: [{ stdout: "" }], trace: [] }, "A");
  assert.match(why, /^the rejection of 3\.6 came with a trace the harness refuses: trace detail "evalTimeMs"/);
});

test("the steps that completed before a rejection answer to their committed expectation", async () => {
  // The observable of a completed step is not the rejection's: a build that printed something else there
  // is at fault, and the case is a `fail` rather than an `unsupported` that would hide it.
  const ad = adapter({ engine: "sh2" });
  const steps = [{ script: "echo one" }, { script: "echo 'sh2: unsupported' >&2; exit 2" }];
  assert.equal((await parityCase(ad, { capture: { fs: true }, steps })).outcome, "defect");
  assert.equal(ad.rejected, true);
  assert.deepEqual(ad.done.map((s) => s.stdout), ["one\n"]);
  assert.equal(ad.reject.at, 1);
  const snap = { steps: [{ ...ad.done[0] }, { stdout: "" }] };
  const obj = { capture: { fs: true }, steps };
  assert.equal(await breachOf(ad, obj, snap, "A"), undefined);
  const wrong = { steps: [{ ...snap.steps[0], stdout: "two\n" }, snap.steps[1]] };
  assert.match(await breachOf(ad, obj, wrong, "A"), /came with steps\[0\]\.stdout: first difference/);
  const status = { steps: [{ ...snap.steps[0], exitCode: 1 }, snap.steps[1]] };
  assert.match(await breachOf(ad, obj, status, "A"), /came with steps\[0\]\.exitCode/);
  // A rejection that ends a step the committed expectation does not hold is no reading of the build.
  assert.match(await breachOf(ad, obj, { steps: [{ stdout: "" }] }, "A"), /^the rejection of 3\.6 ends step 1/);
});

test("the frozen replay set of 3.7 loads its ids once lot BC-0 has committed them", async (t) => {
  assert.equal(replayIds(fileURLToPath(new URL("../corpus/absent.txt", import.meta.url))), null);
  const ids = replayIds();
  if (ids === null) return t.skip("proto/bc/corpus/replay.txt is committed by lot BC-0");
  assert.equal(ids.length, 120);
  const set = await frozen();
  assert.deepEqual(set.missing, []);
  assert.equal(set.results.length, 120);
  assert.deepEqual(set.results.filter((r) => !STATUSES.includes(r.status)), []);
});

test("a feature build loads through the internal kernel option and is classified like any build", async (t) => {
  if (!existsSync(KERNEL_TEST)) return t.skip("dist/test/js/kernel-test is not built");
  const kernel = await kernelOf(KERNEL_TEST);
  assert.equal(typeof kernel.instantiate, "function");
  const r = await runCase({ stage: "A", class: "ok", script: "echo hi > f; cat f" }, { kernel });
  assert.deepEqual(r, { out: "hi\n", err: "", exit: 0, host: null, vfs: { "/home/user/f": { k: "file", b: "hi\n" } } });
  const results = await classify({ ids: ["l2/command-word-nosplit", "l3/comments-and-continuations"], kernel });
  assert.equal(results.length, 2);
  for (const x of results) assert.ok(STATUSES.includes(x.status), `${x.id}: ${x.status}`);
});
