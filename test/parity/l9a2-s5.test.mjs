import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash, defineCommand, getCommandNames } from "../../host/index.js";
import { Bash as BrowserBash } from "../../host/browser.js";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter: sentropic,
  casesDir: path("../cases/l9a2-s5"),
  snapshotsDir: path("../cases/l9a2-s5"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l9a2-s5.json"),
});

test("l9a2-s5 direct: discovery, browser coverage filter, overrange and equality", async () => {
  assert.ok(getCommandNames().includes("timeout"));
  await BrowserBash.precompile(readFileSync(path("../../dist/js/kernel/kernel.core.wasm")));
  const hits = [];
  const browserHits = [];
  const nodeBash = new Bash({ coverage: { hit: (f) => hits.push(f) } });
  const browserBash = new BrowserBash({ coverage: { hit: (f) => browserHits.push(f) } });
  const w = await nodeBash.exec("which timeout; timeout --foreground --preserve-status 1 echo ok");
  assert.deepEqual([w.exitCode, w.stdout, w.stderr], [0, "/usr/bin/timeout\nok\n", ""]);
  assert.ok(hits.includes("cmd:flag:timeout:--foreground") && hits.includes("cmd:flag:timeout:--preserve-status"));
  await browserBash.exec("timeout -k 1 -s TERM 1 echo b");
  assert.ok(browserHits.includes("bash:cmd:SimpleCommand"));
  assert.deepEqual(browserHits.filter((f) => f.startsWith("cmd:flag:")), []);

  for (const dur of ["100000000000000000000d", "18446744073709551615s"]) {
    const ov = await nodeBash.exec(`timeout ${dur} echo no`);
    assert.deepEqual([ov.exitCode, ov.stdout, ov.stderr], [1, "", `timeout: invalid time interval '${dur}'\n`]);
  }
  const eq = await nodeBash.exec("timeout 0 sleep 0; echo $?; timeout 0.05 sleep 0.05; echo $?");
  assert.deepEqual([eq.exitCode, eq.stdout, eq.stderr], [0, "124\n124\n", ""]);

  const lim = new Bash({ executionLimitProfile: "contain", executionLimits: { maxOutputSize: 25 } });
  const okOut = await lim.exec("timeout 1 echo 12345678901234567890");
  assert.deepEqual([okOut.exitCode, okOut.stdout, okOut.stderr], [0, "12345678901234567890\n", ""]);
  const overOut = await lim.exec("timeout 1 echo 12345678901234567890; echo 123456");
  assert.equal(overOut.exitCode, 126);
});

test("l9a2-s5 direct: real-sleep clipping, concurrent exec isolation and cancellation", async () => {
  const slept = [];
  const rb = new Bash({
    sleep: async (ms) => {
      slept.push(ms);
      await new Promise((r) => setTimeout(r, 1));
    },
  });
  assert.equal((await rb.exec("timeout 0.05 sleep 2")).exitCode, 124);
  assert.equal((await rb.exec("timeout 1 sleep 0.03")).exitCode, 0);
  assert.equal((await rb.exec("timeout 0.05 sh -c 'sleep 0.03; sleep 0.05'")).exitCode, 124);
  assert.equal((await rb.exec("timeout 0 sleep 1")).exitCode, 124);
  assert.deepEqual(slept, [50, 30, 30, 20, 0]);

  let release;
  const gate = new Promise((r) => { release = r; });
  const conc = new Bash({
    sleep: async (ms) => { if (ms === 40) await gate; },
  });
  const pA = conc.exec("timeout 0.1 sh -c 'sleep 0.04; sleep 0.04; echo A-ok'");
  const pB = conc.exec("sleep 5; echo B-ok");
  const rB = await pB;
  release();
  const rA = await pA;
  assert.deepEqual([rB.exitCode, rB.stdout, rA.exitCode, rA.stdout], [0, "B-ok\n", 0, "A-ok\n"]);

  const hang = defineCommand("hang", () => new Promise(() => {}));
  const ab = new Bash({ customCommands: [hang] });
  const ac = new AbortController();
  setTimeout(() => ac.abort(), 20);
  const ar = await ab.exec("timeout 10 hang", { signal: ac.signal });
  assert.equal(ar.exitCode, 124);

  const wd = new Bash({ executionLimits: { maxExecutionTimeMs: 25 } });
  const wr = await wd.exec("timeout 10 sh -c 'while :; do :; done'");
  assert.equal(wr.exitCode, 124);
});
