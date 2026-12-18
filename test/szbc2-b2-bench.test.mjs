import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { ADDITIONAL, m4Program, measureAdditional } from "../bench/b2.mjs";
import { test } from "node:test";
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

test("B2 rotates every M4 row across three processes per engine and keeps B1 rows", () => {
  const entries = ["ours", "base", "ref"].map(name => [name, JSON.stringify(name)]);
  const order = [];
  const { rows, rssSeeds } = measureAdditional(entries, (program, flags) => {
    if (!flags.length) return program.includes('"empty"') ? '{"kind":"empty","rss":50}' : '{"kind":"full","rss":100}';
    const name = /import\("([^"]+)"\)/.exec(program)[1];
    const id = /prepareM4\(Bash, "(\w+)"\)/.exec(program)?.[1];
    if (id) order.push(id + name);
    return JSON.stringify({ samples: Array(1000).fill({ ours: 1, base: 2, ref: 10 }[name]), elapsed: 2000 });
  });
  assert.deepEqual(order, Object.keys(M4).flatMap(id =>
    ["ours", "base", "ref", "base", "ref", "ours", "ref", "ours", "base"].map(n => id + n)));
  assert.deepEqual(Object.keys(rows), Object.keys(ADDITIONAL));
  for (const id of Object.keys(M4)) assert.deepEqual(rows[id], { ours: 1, base: 2, baseP95: 2, ref: 10, ratio: 0.1 });
  assert.equal(rssSeeds.length, 3);
});
