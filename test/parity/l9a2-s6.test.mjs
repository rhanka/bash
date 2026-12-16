import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash, getCommandNames } from "../../host/index.js";
import { Bash as BrowserBash } from "../../host/browser.js";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter: sentropic,
  casesDir: path("../cases/l9a2-s6"),
  snapshotsDir: path("../cases/l9a2-s6"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l9a2-s6.json"),
});

test("l9a2-s6 direct: discovery, browser coverage filter and exact zero keyword reports", async () => {
  assert.ok(getCommandNames().includes("time"));
  await BrowserBash.precompile(readFileSync(path("../../dist/js/kernel/kernel.core.wasm")));
  const hits = [];
  const browserHits = [];
  const nodeBash = new Bash({ coverage: { hit: (f) => hits.push(f) } });
  const browserBash = new BrowserBash({ coverage: { hit: (f) => browserHits.push(f) } });

  const kw = await nodeBash.exec("time -p true; \"time\" --portability true; \"time\" -p true");
  assert.deepEqual([kw.exitCode, kw.stdout], [0, ""]);
  assert.equal(kw.stderr, "real 0.00\nuser 0.00\nsys 0.00\n".repeat(3));
  assert.deepEqual(hits.filter((f) => f.startsWith("cmd:flag:time:")), ["cmd:flag:time:-p"]);

  await browserBash.exec("\"time\" -p echo b");
  assert.ok(browserHits.includes("bash:cmd:SimpleCommand"));
  assert.deepEqual(browserHits.filter((f) => f.startsWith("cmd:flag:")), []);

  const zero = await nodeBash.exec("time true; time --; echo $?");
  assert.deepEqual([zero.exitCode, zero.stdout], [0, "127\n"]);
  assert.equal(
    zero.stderr,
    "\nreal\t0m0.000s\nuser\t0m0.000s\nsys\t0m0.000s\nbash: --: command not found\n\nreal\t0m0.000s\nuser\t0m0.000s\nsys\t0m0.000s\n",
  );
});

test("l9a2-s6 direct: virtual delays, real-sleep grant, nested time/timeout and limits", async () => {
  const b = new Bash();
  const kw = await b.exec("time sleep 65.5; time -p sleep 1.25");
  assert.deepEqual([kw.exitCode, kw.stdout], [0, ""]);
  assert.equal(kw.stderr, "\nreal\t1m5.500s\nuser\t0m0.000s\nsys\t0m0.000s\nreal 1.25\nuser 0.00\nsys 0.00\n");

  const reg = await b.exec("\"time\" -f '%e|%E|%U|%S|%M|%P|%C' sleep 65.5; \"time\" -v sleep 0.05");
  assert.deepEqual([reg.exitCode, reg.stdout], [0, ""]);
  assert.equal(
    reg.stderr,
    "65.50|1:05.50|0.00|0.00|0|0%|sleep 65.5\nCommand being timed: sleep 0.05\nElapsed (wall clock) time: 0.05 seconds\nMaximum resident set size (kbytes): 0\n",
  );

  const slept = [];
  const rb = new Bash({ sleep: async (ms) => { slept.push(ms); } });
  const rbs = await rb.exec("time -p sleep 0.05; \"time\" -f '%e' timeout 0.03 sleep 1");
  assert.deepEqual([rbs.exitCode, rbs.stderr, slept], [124, "real 0.05\nuser 0.00\nsys 0.00\n0.03\n", [50, 30]]);

  const unwound = await b.exec("timeout 0.05 \"time\" -o /no.txt sleep 1; echo $?");
  assert.deepEqual([unwound.exitCode, unwound.stdout, unwound.stderr], [0, "124\n", ""]);
  assert.equal(await b.fs.exists("/no.txt"), false);

  await b.fs.writeFile("/blocked", "file");
  const fw = await b.exec("\"time\" -o /blocked/sub -f '%C' sh -c 'exit 5'; echo $?");
  assert.deepEqual([fw.exitCode, fw.stdout, fw.stderr], [0, "5\n", ""]);

  const lim = new Bash({ executionLimitProfile: "contain", executionLimits: { maxOutputSize: 10 } });
  assert.equal((await lim.exec("\"time\" -p true")).exitCode, 126);
});
