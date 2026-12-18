import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Bash as BrowserBash } from "../host/browser.js";
import { Bash, getCommandNames, InMemoryFs, MountableFs } from "../host/index.js";

const INTERNAL = Symbol.for("@sentropic/bash.internal");

function probe(options, sliced = false) {
  const stats = { yields: 0 };
  const bash = new Bash({
    executionLimitProfile: "normal", ...options,
    [INTERNAL]: {
      onEngine(engine) {
        stats.used = () => engine.usage().used;
        const proto = engine.Fiber.prototype;
        for (const key of ["run", "resume"]) {
          const call = proto[key];
          proto[key] = function (...args) {
            const step = call.apply(this, sliced && key === "run" ? [1n] : args);
            if (step.tag === "out-of-fuel") stats.yields++;
            if (step.tag === "done") stats.limit = step.val.limitName;
            return step;
          };
        }
      },
    },
  });
  return { bash, stats };
}

function check({ exitCode, stdout, stderr }, out, code = 0, err = "") {
  assert.deepEqual([exitCode, stdout, stderr], [code, out, err]);
}

test("S8 ordered AWK coverage survives single-unit slices and browser flag filtering", async () => {
  assert.equal(getCommandNames().filter(name => name === "awk").length, 1);
  await BrowserBash.precompile(readFileSync(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url)));
  const ids = new Set();
  for (const name of [
    "4/28-flag-coverage", "5/43b-for-in-and-coverage", "6/49-printf-width", "6/70-statement-coverage",
    "7/71-getline-coverage", "7/82-concat-coverage", "7/87-field-order", "8/65-child-effects", "8/72-pipe-coverage",
    "8/74-guarded-pipe",
  ]) {
    const load = suffix => JSON.parse(readFileSync(new URL(
      `cases/l14a-s${name}.${suffix}.json`, import.meta.url), "utf8"));
    const { cwd, env, files, engine, steps } = load("case");
    const snap = load("snap");
    for (const browser of [false, true]) {
      const hits = [];
      const options = { cwd, env, files, ...engine, coverage: { hit: id => hits.push(id) } };
      const { bash, stats } = browser ? { bash: new BrowserBash(options) } : probe(options, true);
      for (const [i, { script, stdin }] of steps.entries()) {
        const { stdout, exitCode, stderr } = snap.steps[i];
        check(await bash.exec(script, { stdin }), stdout, exitCode, stderr);
      }
      assert.deepEqual(hits, browser ? snap.coverage.filter(id => !id.startsWith("cmd:flag:")) : snap.coverage, name);
      if (!browser) {
        assert.ok(stats.yields > 0, name);
        for (const id of hits) ids.add(id);
      }
    }
  }
  const family = prefix => [...ids].filter(id => id.startsWith(prefix)).sort();
  assert.deepEqual(family("cmd:flag:awk:"), ["cmd:flag:awk:-F", "cmd:flag:awk:-v"]);
  assert.equal(family("awk:stmt:").length, 16);
  assert.equal(family("awk:expr:").length, 18);
});

test("S8 a cached pipe can yield inside both a long record and a final fragment", async () => {
  const line = "x".repeat(65535) + "é";
  const tail = "y".repeat(65536);
  const script = `awk 'BEGIN {
    c="echo ran >> /runs; cat /rows"
    print (c | getline v),v
    print ("echo middle" | getline),$0
    print close(c),(c | getline),$0
    print (c | getline v),v
  }'; cat /runs`;
  for (const sliced of [false, true]) {
    const { bash, stats } = probe({ files: { "/rows": line + "\n" + tail } }, sliced);
    check(await bash.exec(script), `1 ${line}\n1 middle\n0 1 ${tail}\n0 ${line}\nran\n`);
    if (sliced) assert.ok(stats.yields > 32);
  }
});

test("S8 reading a cached line consumes fuel independently of child output", async () => {
  const { bash, stats } = probe({ files: { "/rows": "first\n" + "z".repeat(65536) } }, true);
  const script = `awk 'BEGIN { c="cat /rows"; print (c | getline v); if (more) print (c | getline v) }'`;
  const cost = async more => {
    const before = stats.yields;
    check(await bash.exec(script.replace("awk ", `awk -v more=${more} `)), more ? "1\n1\n" : "1\n");
    return stats.yields - before;
  };
  const first = await cost(0);
  assert.ok(await cost(1) > first + 8);
});
