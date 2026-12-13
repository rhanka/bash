// The replay classification of 3.7: the committed cases of `l2` to `l5` and the 120 frozen ids, read
// against the expectation committed with each case — the snapshot the parity oracle recorded, never a
// fresh run of today's core — on `cur` and, when one is built, on a feature build of 4.2 through the
// internal kernel option (the mechanism of `test/kt.mjs`).
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { adapter, boundaryOf, breachOf, classify, frozen, replayIds, statements, tally } from "../tools/frozen.mjs";
import { runCase as parityCase } from "../../../harness/parity/run.mjs";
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
  // A here-document, a compound word and a `;;` hold statements of their own: the script reads as one.
  for (const s of ["cat <<EOF\nx\nEOF", "if true; then echo a; fi", "case x in x) echo a;; esac", "echo }"]) {
    assert.equal(statements(s), null, s);
  }
  // `>&2` is a stage B construct, so a stage A build stops at the second statement and runs the first.
  assert.deepEqual(boundaryOf("echo hi; echo x >&2", "A"), { at: 1, prefix: "echo hi" });
  assert.equal(boundaryOf("echo hi", "A"), null); // the whole script stays inside stage A
  // `l4/cmd-subst-basics`: the first statement is a command substitution, so nothing precedes it.
  assert.deepEqual(boundaryOf("x=$(printf a); echo \"[$x]\"", "A"), { at: 0, prefix: "" });
});

test("a rejection of 3.6 is `unsupported` only when it is the whole observable of its statement", () => {
  const bytes = { kind: "file", mode: 420, content: { base64: Buffer.from("x").toString("base64") } };
  const removal = { "/home/user/gone": null };
  const snap = { steps: [{ stdout: "a\nb\n" }], fs: { "/home/user/f": bytes, ...removal } };
  // The statement is the first of its step and leaves nothing behind: the contract's own rejection.
  assert.equal(breachOf(ended({ at: 0, stdout: "", diff: {} }), snap), undefined);
  // The statements before it in the same step do run, so their output is the prefix of the committed
  // step and their effect is an entry the committed tree holds.
  assert.equal(breachOf(ended({ at: 0, stdout: "a\n", diff: { "/home/user/f": bytes } }), snap), undefined);
  assert.equal(breachOf(ended({ at: 0, stdout: "", diff: removal }), snap), undefined);
  // Output the earlier statements cannot print, a file the case never holds, and a path whose committed
  // bytes differ are the build's own: the case is no `unsupported`.
  assert.equal(breachOf(ended({ at: 0, stdout: "zz\n", diff: {} }), snap), came(`standard output ${JSON.stringify("zz\n")}`));
  assert.equal(breachOf(ended({ at: 0, stdout: "", diff: { "/home/user/elsewhere": bytes } }), snap), came("files /home/user/elsewhere"));
  assert.equal(breachOf(ended({ at: 0, stdout: "", diff: { "/home/user/f": removal["/home/user/gone"] } }), snap), came("files /home/user/f"));
  // A snapshot that declares no tree says nothing about the filesystem, so nothing is read from it.
  assert.equal(breachOf(ended({ at: 0, stdout: "", diff: { "/home/user/any": bytes } }), { steps: [{ stdout: "" }] }), undefined);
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
  const quiet = "echo 'sh2: unsupported' >&2; exit 2";
  const first = (await play(quiet)).reject;
  assert.deepEqual([first.at, first.stdout, Object.entries(first.diff)], [0, "", []]);
  assert.equal(breachOf(await play(quiet), { steps: [{ stdout: "a\n" }] }), undefined);
  const noisy = (await play("echo hi; echo 'sh2: unsupported' >&2; exit 2")).reject;
  assert.equal(breachOf(ended(noisy), { steps: [{ stdout: "" }] }), came(`standard output ${JSON.stringify("hi\n")}`));
  const wroteAd = await play("printf x > f; echo 'sh2: unsupported' >&2; exit 2");
  const wrote = wroteAd.reject;
  assert.deepEqual(Object.keys(wrote.diff), ["/home/user/f"]);
  assert.equal(breachOf(wroteAd, { steps: [{ stdout: "" }], fs: {} }), came("files /home/user/f"));
  assert.equal(breachOf(wroteAd, { steps: [{ stdout: "" }], fs: wrote.diff }), undefined);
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
  assert.equal(breachOf(ad, snap), undefined);
  const wrong = { steps: [{ ...snap.steps[0], stdout: "two\n" }, snap.steps[1]] };
  assert.match(breachOf(ad, wrong), /came with steps\[0\]\.stdout: first difference/);
  const status = { steps: [{ ...snap.steps[0], exitCode: 1 }, snap.steps[1]] };
  assert.match(breachOf(ad, status), /came with steps\[0\]\.exitCode/);
  // A rejection that ends a step the committed expectation does not hold is no reading of the build.
  assert.match(breachOf(ad, { steps: [{ stdout: "" }] }), /^the rejection of 3\.6 ends step 1/);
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
