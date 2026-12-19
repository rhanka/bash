import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { M3B, m3bProgram, EMPTY_RSS_PROGRAM, m5Program, measureRss, runB1Probes, B1_METRICS } from "./b1.mjs";

function engine(code) {
  const source = `export class Bash { async exec(script) { ${code} } }`;
  return JSON.stringify("data:text/javascript," + encodeURIComponent(source));
}

function child(program, error) {
  const { status, stdout, stderr } = spawnSync(process.execPath,
    ["--input-type=module", "--eval", program], { encoding: "utf8", timeout: 5000 });
  if (error) {
    assert.notEqual(status, 0);
    assert.match(stderr, error);
    assert.equal(stdout, "");
  } else {
    assert.equal(status, 0, stderr);
    return JSON.parse(stdout);
  }
}

test("M3b uses 1000 literal words for F and the arithmetic loop for W", () => {
  const words = /^for i in ([0-9 ]+); do true; done$/.exec(M3B.F)[1].split(" ");
  assert.equal(words.length, 1000);
  words.forEach((word, i) => assert.equal(word, String(i + 1)));
  assert.equal(M3B.W, "i=0; while [[ $i != 1000 ]]; do i=$((i+1)); done");
  assert.throws(() => m3bProgram('"x"', "toString"), /unknown M3b/);
});

const success = '{ stdout: "", stderr: "", exitCode: 0, env: { i: "1000" } }';

for (const form of ["F", "W"]) {
  test(`M3b${form} reuses one shell, discards 20 warmups and meets both sampling floors`, () => {
    const ms = form === "F" ? 1 : 3;
    const url = engine(`
      if (script !== ${JSON.stringify(M3B[form])}) throw Error("wrong loop");
      this.calls = (this.calls ?? 0) + 1;
      globalThis.clock += this.calls <= 20 ? 100 : ${ms};
      return ${success};`);
    const result = child("globalThis.clock = 0; globalThis.performance = { now: () => clock };\n" + m3bProgram(url, form));
    const count = ms === 1 ? 2000 : 1000;
    assert.deepEqual(result.samples, Array(count).fill(ms));
    assert.equal(result.elapsed, count * ms);
  });

  test(`M3b${form} rejects silent zero work even after a successful warmup`, () => {
    const url = engine(`
      this.calls = (this.calls ?? 0) + 1;
      return this.calls <= 20 ? ${success} : {stdout:"", stderr:"", exitCode:0, env:{i:"0"}};`);
    child(m3bProgram(url, form), /did not finish 1000/);
  });
}

test("M3b rejects missing results, wrong streams, status, counter and a stopped clock", () => {
  for (const bad of ["null", '{stdout:"x"}', '{stderr:"warning"}', "{exitCode:1}"]) {
    const url = engine(bad === "null" ? "return null" : `return {...${success}, ...${bad}}`);
    child(m3bProgram(url, "F"), /oracle mismatch/);
  }
  child(m3bProgram(engine(`return {...${success}, env:{}}`), "W"), /did not finish/);
  const program = m3bProgram(engine(`return ${success}`), "W");
  child("globalThis.performance = { now: () => 1 };\n" + program, /invalid duration/);
});

test("M5 measures an empty ESM process and a single checked first exec", () => {
  assert.doesNotMatch(EMPTY_RSS_PROGRAM, /import|Bash|exec\(/);
  const control = child(EMPTY_RSS_PROGRAM);
  assert.equal(control.kind, "empty");
  assert.ok(Number.isSafeInteger(control.rss) && control.rss > 0);
  const url = engine(`
    if (this.called || script !== "echo hi") throw Error("unexpected exec");
    this.called = true;
    process.memoryUsage = () => ({ rss: 123456 });
    return { stdout: "hi\\n", stderr: "", exitCode: 0 };`);
  assert.deepEqual(child(m5Program(url)), { kind: "full", rss: 123456 });
  for (const bad of ['stdout:""', 'stderr:"oops"', "exitCode:1"]) {
    const wrong = engine(`return {stdout:"hi\\n", stderr:"", exitCode:0, ${bad}}`);
    child(m5Program(wrong), /oracle mismatch/);
  }
});

const entries = ["ours", "base", "ref"].map(name => [name, JSON.stringify(name)]);
const label = program => program === EMPTY_RSS_PROGRAM ? "empty" : /import\("([^"]+)"\)/.exec(program)[1];

test("M5 shuffles 30 fresh controls and each engine per seed, subtracting medians in bytes", () => {
  const order = [];
  const seeds = measureRss(entries, (program, flags, cwd) => {
    assert.deepEqual(flags, []);
    assert.equal(cwd, "workspace");
    const name = label(program);
    const round = Math.floor(order.length / 4);
    order.push(name);
    // Median full 150 minus median empty 50 is 100. Median paired delta is 60.
    const empty = name === "empty";
    const rss = (empty ? [10, 50, 100] : [70, 150, 160])[round % 3]
      + (empty ? 0 : { ours: 0, base: 10, ref: 1000 }[name] + Math.floor(round / 30));
    return JSON.stringify({ kind: empty ? "empty" : "full", rss });
  }, "workspace");
  assert.equal(order.length, 360);
  const rounds = Array.from({ length: 90 }, (_, i) => order.slice(4 * i, 4 * i + 4));
  assert.ok(new Set(rounds.map(r => r.join())).size > 1);
  for (const round of rounds) assert.deepEqual(round.sort(), ["base", "empty", "ours", "ref"]);
  assert.equal(new Set(seeds.map(s => s.seed)).size, 3);
  assert.deepEqual(seeds.map(s => s.delta.ours), [100, 101, 102]);
  assert.deepEqual(seeds[0].delta, { ours: 100, base: 110, ref: 1100 });
});

test("M5 rejects missing, swapped or invalid controls and non-positive deltas", () => {
  for (const bad of [undefined, null, 0, -1, 0.5, "100", 1e20, 200, 201, "swap"]) {
    const run = program => JSON.stringify(program === EMPTY_RSS_PROGRAM
      ? { kind: bad === "swap" ? "full" : "empty", rss: bad === "swap" ? 100 : bad }
      : { kind: "full", rss: 200 });
    assert.throws(() => measureRss(entries, run), /M5 (invalid empty RSS|non-positive .* RSS delta)/);
  }
  assert.throws(() => measureRss(entries, () => '{"kind":"empty","rss":1}'), /invalid .* RSS/);
});

const staged = { oursUrl: '"ours"', baseUrl: '"base"', refUrl: '"ref"', prRoot: "workspace" };

function fakeProbe(warm) {
  return runB1Probes({ ...staged, run(program, flags, cwd) {
    assert.equal(cwd, "workspace");
    const name = label(program);
    if (flags.length === 0) {
      return JSON.stringify({ kind: name === "empty" ? "empty" : "full",
        rss: { empty: 40, ours: 45, base: 42, ref: 60 }[name] * 1e6 });
    }
    assert.deepEqual(flags, ["--expose-gc"]);
    return JSON.stringify(warm(name, program.includes("for i in") ? "F" : "W"));
  } });
}

test("B1 rotates engines, divides by each actual reference median and leaves the gate alone", async () => {
  const order = [];
  const result = fakeProbe((name, form) => {
    order.push(form + name);
    const ms = { ours: 2, base: 3, ref: form === "F" ? 8 : 10 }[name];
    const samples = Array(1000).fill(ms);
    if (name === "base") samples.fill(5, 900);
    return { samples, elapsed: 12000 };
  });
  const rotation = ["ours", "base", "ref", "base", "ref", "ours", "ref", "ours", "base"];
  assert.deepEqual(order, ["F", "W"].flatMap(form => rotation.map(name => form + name)));
  assert.equal(result.kind, "info");
  assert.equal("verdict" in result, false);
  assert.deepEqual(result.rows, {
    M3bF: { ours: 2, base: 3, baseP95: 5, ref: 8, ratio: 0.25, oursSpread: 0, baseSpread: 2 / 3 },
    M3bW: { ours: 2, base: 3, baseP95: 5, ref: 10, ratio: 0.2, oursSpread: 0, baseSpread: 2 / 3 },
    M5: { ours: 5e6, base: 2e6, baseP95: 2e6, ref: 20e6, ratio: 0.25, oursSpread: 0, baseSpread: 0 },
  });
  const { METRICS } = await import("./workloads.mjs");
  for (const name of Object.keys(result.rows)) {
    assert.equal(name in METRICS, false);
    assert.equal(B1_METRICS[name].recorded, null);
  }
});

test("missing engines and incomplete or invalid batches cannot yield ratios", () => {
  for (const refUrl of [null, staged.oursUrl]) {
    assert.throws(() => runB1Probes({ ...staged, refUrl }), /distinct staged/);
  }
  const ok = { samples: Array(1000).fill(1), elapsed: 2000 };
  for (const bad of [null, {}, { ...ok, samples: [] }, { ...ok, samples: ok.samples.slice(1) },
    { ...ok, elapsed: 1999 }, { ...ok, elapsed: null }, { ...ok, samples: "1".repeat(1000) }]) {
    assert.throws(() => fakeProbe(() => bad), /invalid M3bF batch/);
  }
  for (const x of [0, -1, Infinity, NaN, "1", null]) {
    assert.throws(() => fakeProbe(name => name === "ref" ? { ...ok, samples: Array(1000).fill(x) } : ok),
      /invalid M3bF batch for ref/);
  }
  assert.throws(() => fakeProbe(() => ({ ...ok, samples: ok.samples.with(999, 0) })), /invalid M3bF/);
  assert.throws(() => fakeProbe(name => name === "ref"
    ? { ...ok, samples: Array(1000).fill(Number.MIN_VALUE) } : ok), /invalid B1 ratio/);
});
