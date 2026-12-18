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

test("S8 67 and 68b child grants follow each shell on a shared volume", async t => {
  const ambient = t.mock.method(globalThis, "fetch", () => assert.fail("ambient fetch"));
  const url = "https://example.invalid/test";
  const script = `awk 'BEGIN {
    print ("cat /m/input" | getline v),v
    print ("curl ${url}" | getline w),w
    print ("echo allowed" | getline z),z
  }'`;
  const calls = [];
  const denied = new Bash({ [INTERNAL]: { onHostCall: r => calls.push(r.tag) } });
  check(await denied.exec(script), "0 \n0 \n1 allowed\n");
  assert.deepEqual(calls, []);
  const fs = new MountableFs({
    mounts: [{ mountPoint: "/m", filesystem: new InMemoryFs({ "/input": "mounted\n" }) }],
  });
  const restricted = new Bash({ fs, commands: ["awk"] });
  const granted = new Bash({
    fs, fetch: async target => {
      calls.push(target);
      return { url: target, status: 200, statusText: "OK", headers: {}, body: "network\n" };
    },
  });
  check(await granted.exec(script), "1 mounted\n1 network\n1 allowed\n");
  check(await restricted.exec(script), "0 \n0 \n0 \n");
  assert.deepEqual(calls, [url]);
  assert.equal(ambient.mock.callCount(), 0);
});

test("S8 67 nested execution stops at the parent budget and leaves a usable shell", async () => {
  const files = {
    "/tree": `awk 'BEGIN { print ("sh /tree" | getline x),x }'`,
    "/work": `awk 'BEGIN { for(i=0;i<5000;i++) n++ }'`,
  };
  for (const [name, cap, child, err] of [
    ["maxExecDepth", 8, "sh /tree", "bash: maximum nested execution depth (8) exceeded"],
    ["maxWorkUnits", 500, "sh /work", "bash: execution: aggregate work limit exceeded (500)"],
    ["maxCommandCount", 4, "echo 1; echo 2; echo 3; echo 4",
      "bash: too many commands executed (>4), increase executionLimits.maxCommandCount"],
    ...["", " >&2"].map(redir => ["maxOutputSize", 16, "echo 12345678901234567890" + redir,
      "bash: pipeline: total output size exceeded (>16 bytes), increase executionLimits.maxOutputSize"]),
    ["maxInputBytes", 6, "echo abc", "awk: aggregate input size limit exceeded (6 bytes)"],
  ]) {
    const { bash, stats } = probe({ executionLimits: { [name]: cap }, files }, true);
    const script = `awk '{ print ("${child}" | getline x),x } END { print "end" }'; echo after`;
    check(await bash.exec(script, { stdin: "row\n" }), "", 126, err + "\n");
    assert.equal(stats.limit, name);
    check(await bash.exec("awk '{print $0}'", { stdin: "ok\n" }), "ok\n");
  }
});

test("S8 67 closing pipes keeps their input and descriptor charges", async () => {
  const script = `awk 'BEGIN { c="echo a; echo b"
    print (c | getline x),x,close(c),(c | getline x),x
    print (c | getline x),x
    print ((c " ") | getline x)
  }'; echo after`;
  for (const [name, cap, err] of [
    ["maxInputBytes", 4, "awk: aggregate input size limit exceeded (4 bytes)"],
    ["maxFileDescriptors", 1, "awk: file cursor limit exceeded (1)"],
  ]) {
    const { bash, stats } = probe({ executionLimits: { [name]: cap } });
    check(await bash.exec(script), "1 a 0 1 b\n0 b\n", 126, err + "\n");
    assert.equal(stats.limit, name);
  }
});
