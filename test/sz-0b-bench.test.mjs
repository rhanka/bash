import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { repoRoot } from "./helpers.mjs";
import { assertCI, resolveNodeEntry, verifyIntegrity } from "../bench/fetch-engines.mjs";
import { findChrome, runBrowserMetrics } from "../bench/browser-metrics.mjs";
import { assertOracle, coldProgram, M1_EXPECT, M1C_EXPECT, METRICS, referencePin } from "../bench/workloads.mjs";

test("the bench refuses outside CI and runs on a GitHub-hosted runner", () => {
  assert.throws(() => assertCI({}), /outside CI/);
  assert.throws(() => assertCI({ GITHUB_ACTIONS: "true" }), /outside CI/); // runner env check
  assert.doesNotThrow(() => assertCI({ GITHUB_ACTIONS: "true", GITHUB_RUN_ID: "1" }));
  const makefile = readFileSync(join(repoRoot, "Makefile"), "utf8");
  assert.match(makefile, /GITHUB_ACTIONS/);
  assert.match(makefile, /refuses to run outside CI/);
});

test("the bench job stages base judges, runs the interleaved bench and uploads the baseline", () => {
  const yml = readFileSync(join(repoRoot, ".github", "workflows", "bench.yml"), "utf8");
  assert.match(yml, /bench\/run\.mjs --base-root/);
  assert.match(yml, /upload-artifact/);
  assert.match(yml, /sz-0b-baseline/);
});

test("the reference pin carries the version, tarball and integrity", () => {
  const pin = referencePin();
  assert.equal(pin.version, "3.6.0");
  assert.equal(pin.tarball, "https://registry.npmjs.org/just-bash/-/just-bash-3.6.0.tgz");
  assert.match(pin.integrity, /^sha512-[A-Za-z0-9+/]+={0,2}$/);
});

test("integrity verification accepts the pinned bytes and rejects tampering", () => {
  const buf = Buffer.from("just-bash-3.6.0");
  const good = `sha512-${createHash("sha512").update(buf).digest("base64")}`;
  assert.equal(verifyIntegrity(buf, good), true);
  assert.equal(verifyIntegrity(Buffer.from("just-bash-3.6.1"), good), false);
  assert.equal(verifyIntegrity(buf, "sha512-!!!"), false);
});

test("entry resolution reads package metadata only", () => {
  assert.equal(resolveNodeEntry({ exports: { ".": { default: "./a.js" } }, main: "./b.js" }), "./a.js");
  assert.equal(resolveNodeEntry({ exports: { ".": "./a.js" } }), "./a.js");
  assert.equal(resolveNodeEntry({ main: "./b.js" }), "./b.js");
  assert.equal(resolveNodeEntry({}), null);
});

test("the oracle asserts the M1 and M1c outputs and the cold program carries them", () => {
  assert.doesNotThrow(() => assertOracle({ ...M1_EXPECT }, M1_EXPECT, "ours"));
  assert.throws(() => assertOracle({ stdout: "hi\n", stderr: "", exitCode: 1 }, M1_EXPECT, "ours"), /oracle mismatch/);
  assert.doesNotThrow(() => assertOracle({ ...M1C_EXPECT }, M1C_EXPECT, "ref"));
  const prog = coldProgram(JSON.stringify("file:///entry.js"));
  assert.ok(prog.includes("echo hi"));
  assert.ok(prog.includes("file:///entry.js"));
  assert.ok(METRICS.M1c && METRICS.M1b && METRICS.M1d);
});

test("without Chrome the browser metrics are follow-up, never a failure", async () => {
  assert.equal(findChrome({ CHROME_PATH: "/nonexistent-chrome" }), null);
  const out = await runBrowserMetrics({ chrome: null });
  assert.equal(out.status, "follow-up");
});
