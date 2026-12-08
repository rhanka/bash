import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { repoRoot, scratch } from "./helpers.mjs";
import { assertCI, assertRefLockfilePin, hasRefLockfile, refConsumerDir, referenceBrowserSizes, referenceInstallArgs, referenceLockOnlyArgs, resolveBrowserEntry, resolveNodeEntry, verifyIntegrity } from "../bench/fetch-engines.mjs";
import { findChrome, runBrowserMetrics } from "../bench/browser-metrics.mjs";
import { g0BaselineProposal, loadJudges, parseBenchArgs, renderMarkdown } from "../bench/run.mjs";
import { assertM1cOracle, assertOracle, coldProgram, M1_EXPECT, M1C_BYTES, M1C_SOURCE, M1C_WARM_SOURCE, METRICS, referencePin, warmProgram } from "../bench/workloads.mjs";

test("the bench refuses outside CI and runs on a GitHub-hosted runner", () => {
  assert.throws(() => assertCI({}), /outside CI/);
  assert.throws(() => assertCI({ GITHUB_ACTIONS: "true" }), /outside CI/); // runner env check
  assert.doesNotThrow(() => assertCI({ GITHUB_ACTIONS: "true", GITHUB_RUN_ID: "1" }));
  const makefile = readFileSync(join(repoRoot, "Makefile"), "utf8");
  assert.match(makefile, /GITHUB_ACTIONS/);
  assert.match(makefile, /refuses to run outside CI/);
});

test("the bench job runs the base runner on the PR tree and uploads the baseline", () => {
  const yml = readFileSync(join(repoRoot, ".github", "workflows", "bench.yml"), "utf8");
  assert.match(yml, /tmp\/bench-base\/bench\/run\.mjs --base-root tmp\/bench-base --pr-root/);
  assert.match(yml, /--allow-g0-bootstrap/); // declared one-time bootstrap only
  assert.match(yml, /upload-artifact/);
  assert.match(yml, /sz-0b-baseline/);
});

test("the bench triggers on bench, workflow and Makefile changes, not only sources", () => {
  const yml = readFileSync(join(repoRoot, ".github", "workflows", "bench.yml"), "utf8");
  for (const p of ["bench/**", "Makefile", ".github/workflows/bench.yml", "kernel/**", "tools/**"]) assert.ok(yml.includes(p), p);
});

test("the bench refuses to judge the PR without the base worktree", () => {
  assert.throws(() => parseBenchArgs([]), /missing --base-root/);
  assert.throws(() => parseBenchArgs(["--base-root", ""]), /missing --base-root/);
  const makefile = readFileSync(join(repoRoot, "Makefile"), "utf8");
  assert.match(makefile, /BENCH_BASE_ROOT/); // make bench in CI forwards the base root
});

test("missing base judges fail closed; only the declared G-0 bootstrap proceeds", async () => {
  await assert.rejects(loadJudges(join(repoRoot, "tmp", "bench-no-such-base")), /is missing/);
  await assert.rejects(loadJudges(join(repoRoot, "tools")), /base judges missing/); // base predates bench/
  const boot = await loadJudges(join(repoRoot, "tools"), { bootstrap: true });
  assert.equal(boot.bootstrap, true);
  assert.match(boot.from, /G-0 bootstrap \(--allow-g0-bootstrap\)/);
  assert.equal(boot.pin.version, "3.6.0");
});

test("a base import error fails closed instead of falling back to PR judges", async () => {
  const base = scratch("sz-0b-bad-base");
  mkdirSync(join(base, "bench"), { recursive: true });
  writeFileSync(join(base, "bench", "speed-gate.mjs"), "throw new Error(\"broken judge\");\n");
  writeFileSync(join(base, "bench", "workloads.mjs"), "export const METRICS = {};\n");
  writeFileSync(join(base, "bench", "fetch-engines.mjs"), "export function assertCI() {}\n");
  writeFileSync(join(base, "bench", "pins.json"), JSON.stringify({ reference: { version: "3.6.0" } }));
  await assert.rejects(loadJudges(base), /base judge import failed/);
});

test("the judges load from a base that already has bench", async () => {
  const base = await loadJudges(repoRoot);
  assert.equal(base.bootstrap, false);
  assert.match(base.from, /base judges/);
  assert.equal(base.pin.version, "3.6.0");
});

test("owner review covers the §8.1 protected paths", () => {
  const owners = readFileSync(join(repoRoot, "CODEOWNERS"), "utf8");
  for (const p of ["size-budget.json", "tools/size-gate.mjs", "tools/pins.json", "tools/fetch-tools.mjs", "bench/**", ".github/workflows/**"]) assert.ok(owners.includes(p), p);
  assert.match(owners, /@rhanka/);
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

test("the reference stages with npm ci from a committed lockfile, else first-run generation", () => {
  assert.deepEqual(referenceInstallArgs(), ["ci", "--ignore-scripts", "--no-audit", "--no-fund"]);
  assert.ok(!referenceInstallArgs().includes("--offline")); // the tree comes from the registry (CI has network)
  assert.ok(referenceLockOnlyArgs().includes("--package-lock-only"));
  const src = readFileSync(join(repoRoot, "bench", "fetch-engines.mjs"), "utf8");
  assert.match(src, /ref-consumer-package-lock\.json/); // first-run lockfile reaches the uploaded results
  assert.match(src, /verifyIntegrity\(buf, pin\.integrity\)/); // the tarball sha512 check stays
  const ours = src.slice(src.indexOf("export function installOurs"));
  assert.match(ours, /--offline/); // ours stays offline
});

test("the ref-consumer template pins just-bash exactly and the lockfile gate is fail-closed", () => {
  const tpl = JSON.parse(readFileSync(join(refConsumerDir(), "package.json"), "utf8"));
  assert.equal(tpl.devDependencies["just-bash"], "3.6.0"); // exact; devDependencies keeps check-no-deps green
  assert.equal(hasRefLockfile(join(repoRoot, "tools")), false);
  const pin = referencePin();
  const good = JSON.stringify({ packages: { "node_modules/just-bash": { version: "3.6.0", integrity: pin.integrity } } });
  assert.equal(assertRefLockfilePin(good, pin), true);
  assert.throws(() => assertRefLockfilePin("not json", pin), /not JSON/);
  assert.throws(() => assertRefLockfilePin(JSON.stringify({ packages: {} }), pin), /!= 3\.6\.0/);
  assert.throws(() => assertRefLockfilePin(JSON.stringify({ packages: { "node_modules/just-bash": { version: "3.6.0", integrity: "sha512-bad" } } }), pin), /integrity/);
});

test("the runner uploads the first-run lockfile and flags the commit follow-up", () => {
  const src = readFileSync(join(repoRoot, "bench", "run.mjs"), "utf8");
  assert.match(src, /resultsDir: outDir/);
  assert.match(src, /bench\/ref-consumer\/package-lock\.json/);
});

test("our own package has zero runtime dependencies, so its install stays offline", () => {
  assert.deepEqual(JSON.parse(readFileSync(join(repoRoot, "package.json"), "utf8")).dependencies, {});
});

test("entry resolution reads package metadata only", () => {
  assert.equal(resolveNodeEntry({ exports: { ".": { default: "./a.js" } }, main: "./b.js" }), "./a.js");
  assert.equal(resolveNodeEntry({ exports: { ".": "./a.js" } }), "./a.js");
  assert.equal(resolveNodeEntry({ main: "./b.js" }), "./b.js");
  assert.equal(resolveNodeEntry({}), null);
});

test("the browser entry resolves from metadata: ./browser export, then the browser field", () => {
  assert.equal(resolveBrowserEntry({ exports: { "./browser": "./b.js" }, browser: "./c.js" }), "./b.js");
  assert.equal(resolveBrowserEntry({ exports: { "./browser": { browser: "./b.js", default: "./d.js" } } }), "./b.js");
  assert.equal(resolveBrowserEntry({ browser: "./c.js", main: "./b.js" }), "./c.js");
  assert.equal(resolveBrowserEntry({ exports: { ".": { browser: "./e.js", default: "./a.js" } } }), "./e.js");
  assert.equal(resolveBrowserEntry({ main: "./b.js" }), "./b.js");
  assert.equal(resolveBrowserEntry({}), null);
});

test("the browser sizes cover the entry plus its relative static imports only", () => {
  const root = scratch("sz-0b-browser");
  writeFileSync(join(root, "package.json"), JSON.stringify({ exports: { "./browser": "./browser.js" } }));
  const entry = "import { x } from './shared.js';\nimport dep from 'some-dep';\nconsole.log(x, dep);\n";
  const shared = "export const x = 1;\n";
  writeFileSync(join(root, "browser.js"), entry);
  writeFileSync(join(root, "shared.js"), shared);
  const out = referenceBrowserSizes(root);
  assert.equal(out.entry, "./browser.js");
  assert.deepEqual(out.files, ["browser.js", "shared.js"]); // bare dep not followed
  assert.equal(out.raw, entry.length + shared.length);
  assert.ok(out.gzip > 0); // tiny fixtures gain weight under gzip; the inequality is not asserted here
});

test("the summary lists open breaches with values and the ratio to just-bash", () => {
  const at = { M1: { ours: 20, base: 20, ref: 118.8 }, M2: { ours: 0.236, base: 0.237, ref: 0.314 }, M3a: { ours: 0.03, base: 0.03, ref: 0.35 }, M1c: { ours: 1.1, base: 1.0, ref: 8.2 } };
  const verdict = (v, ratio) => ({ verdict: v, ratio });
  const openBreaches = [{ metric: "M2", ours: 0.236, base: 0.237, ref: 0.314, ratio: 0.236 / 0.314, ratioCap: 0.54, absolute: 0.2 }];
  const md = renderMarkdown({ judgesFrom: "base judges x", attempt: 1, verdict: "pass", metrics: at,
    decision: { metrics: { M1: verdict("pass", 0.17), M2: verdict("open breach", 0.752), M3a: verdict("pass", 0.09), M1c: verdict("pass", 0.18) } },
    openBreaches, sizes: { totalRaw: 1, totalGzip: 1, files: 1, browserEntry: "./b.js", browserFiles: ["b.js"], browserRaw: 10, browserGzip: 8 },
    names: { ours: { via: "getCommandNames()", count: 12 }, ref: { via: "getCommandNames()", count: 85 } },
    ownerNotices: [], baseline: { M1c: {} } }, { METRICS });
  assert.match(md, /Open breaches \(G1 must close\):/);
  assert.match(md, /M2: ours 0\.236 vs base 0\.237, ref 0\.314, ratio to just-bash 0\.752/);
  assert.match(md, /browser entry \.\/b\.js \(1 file\(s\)\)/);
});

test("the oracle asserts the M1 and M1c outputs and the cold program carries them", () => {
  assert.doesNotThrow(() => assertOracle({ ...M1_EXPECT }, M1_EXPECT, "ours"));
  assert.throws(() => assertOracle({ stdout: "hi\n", stderr: "", exitCode: 1 }, M1_EXPECT, "ours"), /oracle mismatch/);
  assert.doesNotThrow(() => assertM1cOracle({ stdout: "10\n", stderr: "", exitCode: 0 }, "ref"));
  assert.doesNotThrow(() => assertM1cOracle({ stdout: "  10\n", stderr: "", exitCode: 0 }, "ours")); // wc padding differs across engines
  assert.throws(() => assertM1cOracle({ stdout: "9\n", stderr: "", exitCode: 0 }, "ref"), /oracle mismatch/);
  assert.throws(() => assertM1cOracle({ stdout: "10\n", stderr: "", exitCode: 1 }, "ref"), /oracle mismatch/);
  const prog = coldProgram(JSON.stringify("file:///entry.js"));
  assert.ok(prog.includes("echo hi"));
  assert.ok(prog.includes("file:///entry.js"));
  assert.ok(METRICS.M1c && METRICS.M1b && METRICS.M1d);
});

test("M1c times the first exec of a not-yet-run command in a warmed shell", () => {
  const prog = warmProgram(JSON.stringify("file:///entry.js"), "M1c");
  assert.ok(prog.includes(JSON.stringify(M1C_WARM_SOURCE))); // shells warm on echo runs
  assert.ok(prog.includes(JSON.stringify(M1C_SOURCE))); // then the first exec of wc
  assert.ok(prog.indexOf(M1C_WARM_SOURCE) < prog.indexOf(M1C_SOURCE));
  assert.equal(M1C_BYTES, 10);
});

test("the G-0 run records the M1c baseline proposal and logs it in the summary", () => {
  const baseline = g0BaselineProposal({ M1c: { ours: 1.1, ref: 8.2, base: 1.0 } });
  assert.deepEqual(baseline.M1c, { ref: 8.2, ours: 1.1, base: 1.0 });
  assert.match(baseline.note, /OD14/);
  const at = { M1: { ours: 20, base: 20, ref: 118.8 }, M2: { ours: 0.1, base: 0.1, ref: 0.37 }, M3a: { ours: 0.03, base: 0.03, ref: 0.35 }, M1c: { ours: 1.1, base: 1.0, ref: 8.2 } };
  const verdict = (ratio) => ({ verdict: "pass", ratio });
  const md = renderMarkdown({ judgesFrom: "G-0 bootstrap (--allow-g0-bootstrap): x", attempt: 1, verdict: "pass",
    metrics: at, decision: { metrics: { M1: verdict(0.17), M2: verdict(0.27), M3a: verdict(0.09), M1c: verdict(0.18) } },
    sizes: { totalRaw: 1, totalGzip: 1, files: 1 },
    names: { ours: { via: "getCommandNames()", count: 12 }, ref: { via: "getCommandNames()", count: 85 } },
    ownerNotices: [], baseline }, { METRICS });
  assert.match(md, /G-0 bootstrap \(--allow-g0-bootstrap\)/);
  assert.match(md, /G-0 baseline proposal.*M1c reference 8\.200 ms/);
});

test("the Chrome lookup is hermetic: the injected lookup decides", () => {
  const none = () => false;
  assert.equal(findChrome({ CHROME_PATH: "/nonexistent-chrome" }, none), null);
  assert.equal(findChrome({}, none), null); // holds even with /usr/bin/google-chrome present
  assert.equal(findChrome({ CHROME_PATH: "/fake/chrome" }, (p) => p === "/fake/chrome"), "/fake/chrome");
});

test("without Chrome the browser metrics are follow-up, never a failure", async () => {
  const out = await runBrowserMetrics({ chrome: null });
  assert.equal(out.status, "follow-up");
});
