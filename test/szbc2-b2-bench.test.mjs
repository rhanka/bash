import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import { repoRoot, scratch } from "./helpers.mjs";
import { loadJudges, measureRequired, probeEngine, renderMarkdown, verifyEngines } from "../bench/run.mjs";
import { ADDITIONAL, CAPS, REQUIRED, baselineProposal, judgeRequired, m4Program, measureAdditionalRow, runAttempts } from "../bench/b2.mjs";
import { measureBatch } from "../bench/b1.mjs";
import { Bash } from "../dist/js/index.js";
import { fixture10k, M4, prepareM4 } from "../bench/m4.mjs";

test("M4 verifies the four L12 snapshots on the release and checks the timing scripts", async () => {
  const input = fixture10k();
  assert.equal(input.length, 328821);
  assert.equal(input.split("\n").length - 1, 10000);
  assert.deepEqual(Object.keys(M4), ["M4_grep", "M4_sed", "M4_awk", "M4_sort"]);
  for (const id of Object.keys(M4)) {
    const { bash, script, stdout } = await prepareM4(Bash, id);
    assert.equal(script.endsWith(" > /dev/null"), ["M4_sed", "M4_sort"].includes(id));
    const r = await bash.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [stdout, "", 0], id);
  }
});

test("silent no-ops cannot satisfy the redirected M4 oracles", async () => {
  class Stub {
    async exec() { return { stdout: "", stderr: "", exitCode: 0 }; }
  }
  for (const id of Object.keys(M4)) await assert.rejects(prepareM4(Stub, id), /oracle mismatch/);
});

test("M4 checks timed results after all 20 warmups", () => {
  const fake = `export class Bash {
    calls = 0;
    async exec() {
      return { stdout: ++this.calls <= 21 ? "2424\\n" : "0\\n", stderr: "", exitCode: 0 };
    }
  }`;
  const url = JSON.stringify("data:text/javascript," + encodeURIComponent(fake));
  assert.throws(() => execFileSync(process.execPath,
    ["--input-type=module", "--eval", m4Program(url, "M4_grep")], { stdio: "pipe" }), /M4_grep oracle mismatch/);
});

test("B2 rotates every M4 row across three processes per engine", () => {
  const entries = ["ours", "base", "ref"].map(name => [name, JSON.stringify(name)]);
  const order = [];
  const run = program => {
    const name = /import\("([^"]+)"\)/.exec(program)[1];
    const id = /prepareM4\(Bash, "(\w+)"\)/.exec(program)?.[1];
    if (id) order.push(id + name);
    return JSON.stringify({ samples: Array(30).fill({ ours: 1, base: 2, ref: 10 }[name]), elapsed: 1500 });
  };
  const ids = Object.keys(M4);
  const rows = Object.fromEntries(ids.map(id => [id, measureAdditionalRow(entries, id, run).row]));
  assert.deepEqual(order, ids.flatMap(id =>
    ["ours", "base", "ref", "base", "ref", "ours", "ref", "ours", "base"].map(n => id + n)));
  for (const id of Object.keys(M4)) assert.deepEqual(rows[id], { ours: 1, base: 2, baseP95: 2, ref: 10, ratio: 0.1, oursSpread: 0, baseSpread: 0 });
});

test("M4 accepts only L12 batches and the slow reference exception", () => {
  const entries = [["ours", "ours"], ["base", "base"], ["ref", "ref"]];
  function measure(name, count, elapsed) {
    return measureBatch(entries, "M4_sort", url => url, role => JSON.stringify(
      role === name ? { samples: Array(count).fill(1), elapsed } : { samples: Array(30).fill(1), elapsed: 1500 }
    ), repoRoot);
  }
  assert.doesNotThrow(() => measure("ref", 10, 4000));
  assert.throws(() => measure("ref", 10, 3999), /invalid M4_sort batch/);
  assert.throws(() => measure("ref", 9, 4000), /invalid M4_sort batch/);
  assert.throws(() => measure("base", 10, 4000), /invalid M4_sort batch/);
  assert.throws(() => measure("ours", 30, 1499), /invalid M4_sort batch/);
});

test("M4 weights all three seed distributions equally", () => {
  const entries = [["ours", "ours"], ["base", "base"], ["ref", "ref"]];
  let baseBatches = 0;
  const row = measureBatch(entries, "M4_sort", url => url, role => {
    const samples = role === "base"
      ? [[...Array(95).fill(1), ...Array(5).fill(100)], [...Array(28).fill(2), 9, 9], Array(30).fill(3)][baseBatches++]
      : Array(30).fill(1);
    return JSON.stringify({ samples, elapsed: 1500 });
  });
  assert.equal(row.base, 2);
  assert.equal(row.baseP95, 3);
});

test("the entry point verifies engines before timing and dispatch controls baseline recording", () => {
  const src = readFileSync(join(repoRoot, "bench/run.mjs"), "utf8").split("async function main(")[1];
  assert.match(src, /verifyEngines\(labels,[^;]+;[\s\S]+measureRequired\(labels,/);
  assert.match(src, /baseline: fullTable \? b2\.baselineProposal\(pass, decision\) : null/);
});

test("the default engine drives a real Fiber even when a stub could echo the same text", async () => {
  class Stub {
    async exec() { return { stdout: "hi\n", stderr: "", exitCode: 0 }; }
  }
  await probeEngine(Bash, "ours");
  await assert.rejects(probeEngine(Stub, "base"), /wrong engine/);
});

test("swapping distinct staged URLs or loading a different release fails before timing", () => {
  const engines = scratch("b2");
  const opts = { engines, prRoot: repoRoot, baseRoot: repoRoot };
  const root = join(engines, "ours/consumer/node_modules/@sentropic/bash");
  mkdirSync(join(root, "dist/js/kernel"), { recursive: true });
  writeFileSync(join(root, "package.json"), JSON.stringify({ name: "@sentropic/bash" }));
  writeFileSync(join(root, "dist/js/kernel/kernel.core.wasm"), "other");
  const entry = join(root, "index.js");
  writeFileSync(entry, "");
  const quoted = path => JSON.stringify(pathToFileURL(path));
  assert.throws(() => verifyEngines([["ours", quoted(entry)]], opts), /packed core differs/);
  assert.throws(() => verifyEngines([["ours", quoted(import.meta.filename)], ["base", quoted(entry)]], opts), /escapes/);
  const ref = join(engines, "ref/consumer/node_modules/just-bash");
  mkdirSync(ref, { recursive: true });
  writeFileSync(join(ref, "package.json"), JSON.stringify({ name: "just-bash", version: "3.5.0" }));
  const core = "dist/js/kernel/kernel.core.wasm";
  const base = join(engines, "base/consumer/node_modules/@sentropic/bash");
  mkdirSync(dirname(join(base, core)), { recursive: true });
  for (const pkg of [root, base]) {
    writeFileSync(join(pkg, "index.js"), "");
    writeFileSync(join(pkg, "package.json"), JSON.stringify({ name: "@sentropic/bash" }));
    writeFileSync(join(pkg, core), readFileSync(join(repoRoot, core)));
  }
  const labels = [["ours", quoted(entry)], ["base", quoted(join(base, "index.js"))], ["ref", quoted(join(ref, "index.js"))]];
  assert.throws(() => verifyEngines(labels, { ...opts, pin: { name: "just-bash", version: "3.6.0" } }, () => {}),
    /wrong engine for ref/);
});

function readings(caps = CAPS) {
  return Object.fromEntries(REQUIRED.map(id => {
    const { absolute, recorded, ratioCap } = caps[id];
    const ref = recorded ?? absolute / ratioCap;
    const half = Math.min(absolute, ref * ratioCap) / 2;
    const ours = id === "M5" ? Math.round(half) : half;
    return [id, { ours, ref, base: ours, baseP95: 2 * ours }];
  }));
}

test("every Node row requires three medians and a finite base p95", () => {
  assert.deepEqual(REQUIRED, ["M1", "M2", "M3a", "M3bF", "M3bW", "M4_grep", "M4_sed", "M4_awk", "M4_sort", "M5", "M1c"]);
  for (const id of REQUIRED) {
    const rows = readings();
    delete rows[id];
    assert.throws(() => judgeRequired(rows), new RegExp(id));
    for (const [key, value] of Object.entries({ ours: null, base: NaN, ref: 0, baseP95: Infinity })) {
      const bad = readings();
      bad[id][key] = value;
      assert.throws(() => judgeRequired(bad), new RegExp(id + "\\." + key));
    }
  }
});

test("record missing bands once and distinguish a new breach from a pinned one", () => {
  // Exercise the transition even after B3 fills the runner records.
  const pending = { ...CAPS, ...ADDITIONAL };
  const rows = readings(pending);
  const first = judgeRequired(rows, pending, {});
  assert.equal(first.verdict, "pass");
  assert.equal(first.releaseReady, false);
  const { recorded } = baselineProposal(rows, first, pending, {});
  assert.deepEqual(Object.keys(recorded).sort(), Object.keys(ADDITIONAL).sort());
  const frozen = { ...CAPS };
  for (const [id, ref] of Object.entries(recorded)) frozen[id] = { ...CAPS[id], recorded: ref };
  assert.equal(judgeRequired(rows, frozen, {}).releaseReady, true);
  rows.M4_sort = { ours: 4.1, base: 4, baseP95: 6, ref: 10 };
  assert.equal(judgeRequired(rows, frozen, {}).verdict, "fail");
  rows.M4_sort.base = 4.1;
  const open = judgeRequired(rows, frozen, {});
  assert.equal(open.metrics.M4_sort.verdict, "open breach");
  assert.equal(open.releaseReady, false);
  const { breachCeilings } = baselineProposal(rows, open, frozen, {});
  assert.deepEqual(breachCeilings, { M4_sort: 4.1 });
  assert.deepEqual(baselineProposal(rows, open, frozen, breachCeilings), { recorded: {}, breachCeilings: {} });
  Object.assign(rows.M4_sort, { ours: 4.61, base: 4.6 });
  assert.equal(judgeRequired(rows, frozen, breachCeilings).verdict, "fail");
  rows.M4_sort.ref = 13;
  assert.equal(judgeRequired(rows, frozen, {}).verdict, "void");
});

test("void retries stop at the first valid table or after three retries without recording", () => {
  const rows = readings();
  const bad = { ...rows, M1: { ...rows.M1, ref: 500 } };
  const failed = runAttempts(() => ({ rows: bad }));
  assert.equal(failed.attempt, 4);
  assert.equal(failed.decision.verdict, "void");
  assert.equal(baselineProposal(bad, failed.decision), null);
  const recovered = runAttempts((n, ids) => {
    if (n === 1) {
      assert.deepEqual(ids, REQUIRED);
      return { rows: bad, rssSeeds: [123] };
    }
    assert.deepEqual(ids, ["M1"]);
    return { rows: { M1: rows.M1 } };
  });
  assert.deepEqual(recovered.rows, rows);
  assert.deepEqual(recovered.rssSeeds, [123]);
  assert.throws(() => runAttempts(n => ({ rows: n === 1 ? bad : {} })), /missing measurement M1/);
  assert.equal(recovered.attempt, 2);
  assert.equal(recovered.decision.verdict, "pass");
});

test("base judges combine the pinned methods and B2 in one summary with independent caps", async () => {
  const judges = await loadJudges(repoRoot);
  const entries = ["ours", "base", "ref"].map(name => [name, JSON.stringify(name)]);
  const data = readings();
  const { rows, decision, attempt } = measureRequired(entries, judges, repoRoot, program => {
    if (program.includes('kind: "empty"')) return '{"kind":"empty","rss":1000000}';
    const name = /import\("([^"]+)"\)/.exec(program)[1];
    if (program.includes("tCold")) return JSON.stringify({ tCold: data.M1[name] });
    if (program.includes('kind: "full"')) return JSON.stringify({ kind: "full", rss: Math.round(data.M5[name]) + 1e6 });
    const warm = /prepareM4\(Bash, "(\w+)"\)/.exec(program)?.[1] ?? /M3b[FW]/.exec(program)?.[0];
    if (warm) return JSON.stringify({ samples: Array(1000).fill(data[warm][name]), elapsed: 2000 });
    const id = program.includes("m1c-probe") ? "M1c" : program.includes("echo hi") ? "M3a" : "M2";
    return JSON.stringify(Array(id === "M1c" ? 300 : 1000).fill(data[id][name]));
  });
  assert.equal(attempt, 1);
  assert.equal(decision.verdict, "pass");
  const md = renderMarkdown({ required: REQUIRED, metrics: rows, decision, attempt, verdict: decision.verdict,
    names: {}, sizes: {}, ownerNotices: [] }, { METRICS: judges.b2.CAPS });
  for (const id of REQUIRED) {
    assert.ok(md.includes(`| ${id} |`));
    assert.equal(rows[id].baseP95, data[id].base);
  }
  assert.deepEqual(Object.keys(M4).map(id => [CAPS[id].ratioCap, CAPS[id].absolute]),
    [[0.18, 2], [0.11, 8], [0.13, 8], [0.43, 4]]);
});
