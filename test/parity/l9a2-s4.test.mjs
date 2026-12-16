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
  casesDir: path("../cases/l9a2-s4"),
  snapshotsDir: path("../cases/l9a2-s4"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l9a2-s4.json"),
});

test("l9a2-s4 direct: xargs discovery, browser coverage filter, non-UTF8 bytes and sequential -P", async () => {
  assert.ok(getCommandNames().includes("xargs"));
  await BrowserBash.precompile(readFileSync(path("../../dist/js/kernel/kernel.core.wasm")));
  const hits = [];
  const browserHits = [];
  const nodeBash = new Bash({ coverage: { hit: (f) => hits.push(f) } });
  const browserBash = new BrowserBash({ coverage: { hit: (f) => browserHits.push(f) } });
  const w = await nodeBash.exec("which xargs; printf 'ok\\n' | xargs -n 1 -r echo");
  assert.deepEqual([w.exitCode, w.stdout, w.stderr], [0, "/usr/bin/xargs\nok\n", ""]);
  assert.ok(hits.includes("cmd:flag:xargs:-n") && hits.includes("cmd:flag:xargs:-r"));
  await browserBash.exec("printf 'a' | xargs -n 1 -r echo");
  assert.ok(browserHits.includes("bash:cmd:SimpleCommand"));
  assert.deepEqual(browserHits.filter((f) => f.startsWith("cmd:flag:")), []);

  let active = 0;
  let maxActive = 0;
  const seen = [];
  const custom = defineCommand("probe", async (args) => {
    active += 1;
    maxActive = Math.max(maxActive, active);
    seen.push(args[0]);
    await new Promise((r) => setTimeout(r, args[0] === "first" ? 15 : 1));
    active -= 1;
    return { stdout: `${args[0]}\n`, stderr: "", exitCode: 0 };
  });
  const pb = new Bash({ customCommands: [custom] });
  const pr = await pb.exec("printf 'first\\nsecond\\n' | xargs -P 2 -n 1 probe");
  assert.deepEqual([pr.exitCode, pr.stdout, maxActive, seen], [0, "first\nsecond\n", 1, ["first", "second"]]);

  const rawOut = [];
  const rawProbe = defineCommand("rawp", (args) => {
    rawOut.push(...args);
    return { stdout: "", stderr: "", exitCode: 0 };
  });
  const rb = new Bash({ customCommands: [rawProbe] });
  await rb.fs.writeFile("/in", new Uint8Array([0x78, 0xa0, 0xff, 0xc2, 0xa0, 0x79]));
  const rr = await rb.exec("xargs rawp < /in");
  assert.deepEqual([rr.exitCode, rawOut], [0, ["x\u00a0ÿ", "y"]]);
});
