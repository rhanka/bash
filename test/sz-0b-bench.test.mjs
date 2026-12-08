import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { join, resolve, sep } from "node:path";
import { test } from "node:test";
import { repoRoot, scratch } from "./helpers.mjs";
import { assertCI, assertRefLockfilePin, hasRefLockfile, installReference, refConsumerDir, referenceBrowserSizes, referenceInstallArgs, resolveBrowserEntry, resolveNodeEntry, verifyIntegrity } from "../bench/fetch-engines.mjs";
import { browserProbeStatus, browserReport, EXCLUDED_PATHS, findChrome, locateOurs, runBrowserMetrics, startThrottledServer } from "../bench/browser-metrics.mjs";
import { assertEntryInside, g0BaselineProposal, loadJudges, parseBenchArgs, renderMarkdown } from "../bench/run.mjs";
import { assertM1cOracle, assertOracle, coldProgram, M1_EXPECT, M1C_BYTES, M1C_SOURCE, METRICS, m1cSingleProgram, MIN_ROUNDS, OPEN_BREACH_CEILING, referencePin, warmInterleavedProgram, WARM_CALLS, WARM_MS } from "../bench/workloads.mjs";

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
  assert.ok(!yml.includes("--allow-g0-bootstrap")); // impossible once main has bench/
  assert.match(yml, /tmp\/bench-base\/bench\/browser-metrics\.mjs/); // base copy, not PR
  assert.match(yml, /cache\/restore/); // restore on PRs, not save
  assert.match(yml, /upload-artifact/);
  assert.match(yml, /sz-0b-baseline/);
});

test("the bench builds the base before any PR code with separate tool dirs", () => {
  const yml = readFileSync(join(repoRoot, ".github", "workflows", "bench.yml"), "utf8");
  const baseIdx = yml.indexOf("git worktree add tmp/bench-base");
  const baseToolsIdx = yml.indexOf("tmp/tools-base");
  const baseBuildIdx = yml.indexOf("node tmp/bench-base/tools/fetch-tools.mjs");
  const prFetchIdx = yml.indexOf("tmp/tools-pr\" node tools/fetch-tools.mjs");
  assert.ok(baseIdx > 0 && baseBuildIdx > baseIdx && prFetchIdx > baseBuildIdx);
  assert.ok(yml.includes("tmp/tools-base") && yml.includes("tmp/tools-pr")); // separate tool dirs
});

test("the bench triggers on bench, workflow and Makefile changes, not only sources", () => {
  const yml = readFileSync(join(repoRoot, ".github", "workflows", "bench.yml"), "utf8");
  for (const p of ["bench/**", "Makefile", ".github/workflows/bench.yml", "kernel/**", "tools/**"]) assert.ok(yml.includes(p), p);
  for (const p of [".cargo/**", "packages/**", "package-lock.json", "rust-toolchain.toml"]) assert.ok(yml.includes(p), p);
});

test("the bench refuses to judge the PR without the base worktree", () => {
  assert.throws(() => parseBenchArgs([]), /missing --base-root/);
  assert.throws(() => parseBenchArgs(["--base-root", ""]), /requires a value/); // empty value = missing
  const makefile = readFileSync(join(repoRoot, "Makefile"), "utf8");
  assert.match(makefile, /BENCH_BASE_ROOT/); // make bench in CI forwards the base root
  assert.match(makefile, /\$\$\{BENCH_BASE_ROOT\}\/bench\/run\.mjs/); // base copy of the runner
});

test("BENCH_ARGS is validated: unknown flags fail", () => {
  assert.throws(() => parseBenchArgs(["--base-root", "x", "--evil"]), /unknown argument/);
  assert.throws(() => parseBenchArgs(["--base-root"]), /requires a value/);
  // Known flags still parse.
  const p = parseBenchArgs(["--base-root", "x", "--pr-root", "y", "--out", "z"]);
  assert.ok(p.baseRoot.endsWith("x") && p.prRoot.endsWith("y") && p.outDir.endsWith("z"));
  // Without --pr-root the PR tree is the workspace the runner ran in, never the
  // judge's own repoRoot: a base copy of the runner lives under the base tree,
  // so repoRoot would benchmark base against base.
  const dflt = parseBenchArgs(["--base-root", "x"]);
  assert.equal(dflt.prRoot, resolve(process.cwd()));
  assert.ok(!dflt.outDir.includes(`${sep}bench${sep}tmp`), dflt.outDir);
});

test("BENCH_ARGS rejects bare tokens, flag-as-value, unknown flags and keeps the last value", () => {
  assert.throws(() => parseBenchArgs(["-base-root", "x"]), /unexpected token/);
  assert.throws(() => parseBenchArgs(["--base-root", "x", "typo"]), /unexpected token/);
  assert.throws(() => parseBenchArgs(["--base-root", "x", "--out=z"]), /unknown argument/);
  assert.throws(() => parseBenchArgs(["--out", "--allow-g0-bootstrap", "--base-root", "x"]), /--out requires a value/);
  assert.throws(() => parseBenchArgs(["--base-root", "x", "--pr-root", ""]), /--pr-root requires a value/); // empty = missing
  // A repeated flag keeps the last value, so `make bench BENCH_ARGS="--out d"`
  // overrides the `--out tmp/bench-results` the Makefile prepends.
  const twice = parseBenchArgs(["--base-root", "b1", "--base-root", "b2", "--out", "d1", "--out", "d2"]);
  assert.ok(twice.baseRoot.endsWith("b2") && twice.outDir.endsWith("d2"), JSON.stringify(twice));
  assert.equal(parseBenchArgs(["--base-root", "x", "--allow-g0-bootstrap"]).bootstrap, true);
});

test("missing base judges fail closed; only the declared G-0 bootstrap proceeds", async () => {
  await assert.rejects(loadJudges(join(repoRoot, "tmp", "bench-no-such-base")), /is missing/);
  await assert.rejects(loadJudges(join(repoRoot, "tools")), /base judges missing/); // base predates bench/
  const boot = await loadJudges(join(repoRoot, "tools"), { bootstrap: true });
  assert.equal(boot.bootstrap, true);
  assert.match(boot.from, /G-0 bootstrap \(--allow-g0-bootstrap\)/);
  assert.equal(boot.pin.version, "3.6.0");
});

test("--allow-g0-bootstrap is impossible once the base has bench", async () => {
  await assert.rejects(loadJudges(repoRoot, { bootstrap: true }), /--allow-g0-bootstrap refused/);
});

test("bootstrap is refused whenever ANY base judge file exists, naming that file", async () => {
  const base = scratch("sz-0b-partial");
  mkdirSync(join(base, "bench"), { recursive: true });
  writeFileSync(join(base, "bench", "workloads.mjs"), "export const METRICS = {};\n");
  // The refusal names the judge that is actually there, not JUDGE_FILES[0].
  await assert.rejects(loadJudges(base, { bootstrap: true }), /already has bench\/workloads\.mjs/);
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
  const owners = readFileSync(join(repoRoot, ".github", "CODEOWNERS"), "utf8");
  for (const p of ["CODEOWNERS", ".github/**", "Makefile", ".github/workflows/**", "bench/**", "size-budget.json"]) assert.ok(owners.includes(p), p);
  assert.ok(owners.includes("tools/**"), "tools/**");
  assert.ok(owners.includes(".cargo/**"), ".cargo/**");
  assert.ok(owners.includes("kernel/Cargo.toml"), "kernel/Cargo.toml");
  assert.ok(owners.includes("kernel/build.rs"), "kernel/build.rs");
  // No stale single-file tools/* entries (widened to tools/**).
  assert.ok(!owners.includes("tools/build.mjs @"), "must be tools/**");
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

test("the reference stages with npm ci from a committed lockfile", () => {
  assert.deepEqual(referenceInstallArgs(), ["ci", "--ignore-scripts", "--no-audit", "--no-fund"]);
  assert.ok(!referenceInstallArgs().includes("--offline")); // the tree comes from the registry (CI has network)
  const src = readFileSync(join(repoRoot, "bench", "fetch-engines.mjs"), "utf8");
  assert.ok(!src.includes("verifyIntegrity(buf, pin.integrity)"), "no pre-fetch double download");
  assert.ok(!src.includes("ref-consumer-package-lock.json")); // no first-run generation
  assert.match(src, /reference lockfile missing/); // missing lockfile fails closed
  const ours = src.slice(src.indexOf("export function installOurs"));
  assert.match(ours, /--offline/); // ours stays offline
});

test("the ref-consumer template pins just-bash exactly and the lockfile gate is fail-closed", () => {
  const tpl = JSON.parse(readFileSync(join(refConsumerDir(), "package.json"), "utf8"));
  assert.equal(tpl.devDependencies["just-bash"], "3.6.0"); // exact; devDependencies keeps check-no-deps green
  assert.equal(hasRefLockfile(join(repoRoot, "tools")), false);
  const pin = referencePin();
  const good = JSON.stringify({ lockfileVersion: 3, packages: {
    "": { name: "x", version: "0.0.0" },
    "node_modules/just-bash": { version: "3.6.0", integrity: pin.integrity, resolved: pin.tarball },
  } });
  assert.equal(assertRefLockfilePin(good, pin), true);
  assert.throws(() => assertRefLockfilePin("not json", pin), /not JSON/);
  assert.throws(() => assertRefLockfilePin(JSON.stringify({ lockfileVersion: 1, packages: {} }), pin), /lockfileVersion/);
  assert.throws(() => assertRefLockfilePin(JSON.stringify({ lockfileVersion: 3, packages: {} }), pin), /!= 3\.6\.0/);
  assert.throws(() => assertRefLockfilePin(JSON.stringify({ lockfileVersion: 3, packages: { "node_modules/just-bash": { version: "3.6.0", integrity: "sha512-bad", resolved: pin.tarball } } }), pin), /integrity/);
  // Resolved must be the pinned tarball.
  assert.throws(() => assertRefLockfilePin(JSON.stringify({ lockfileVersion: 3, packages: { "node_modules/just-bash": { version: "3.6.0", integrity: pin.integrity, resolved: "https://evil.example/a.tgz" } } }), pin), /resolved/);
  // Every package must resolve from the registry with a sha512 integrity.
  const badOrigin = JSON.stringify({ lockfileVersion: 3, packages: {
    "node_modules/just-bash": { version: "3.6.0", integrity: pin.integrity, resolved: pin.tarball },
    "node_modules/evil": { version: "1.0.0", integrity: "sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==", resolved: "https://evil.example/a.tgz" },
  } });
  assert.throws(() => assertRefLockfilePin(badOrigin, pin), /not resolved from the registry/);
  const badIntegrity = JSON.stringify({ lockfileVersion: 3, packages: {
    "node_modules/just-bash": { version: "3.6.0", integrity: pin.integrity, resolved: pin.tarball },
    "node_modules/evil": { version: "1.0.0", integrity: "sha256-short", resolved: "https://registry.npmjs.org/evil/-/evil-1.0.0.tgz" },
  } });
  assert.throws(() => assertRefLockfilePin(badIntegrity, pin), /sha512 integrity/);
});

test("a missing reference lockfile fails instead of installing live", () => {
  const src = readFileSync(join(repoRoot, "bench", "fetch-engines.mjs"), "utf8");
  assert.ok(!src.includes("referenceLockOnlyArgs(),"));
  assert.match(src, /throw new Error\("reference lockfile missing/);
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

test("the browser entry is metadata-only: no just-bash content beyond package.json is read", () => {
  // Clean room: the browser helper resolves the entry from package.json
  // exports/browser metadata only. An injected reader proves no other file
  // content is read (the helper never decodes or parses just-bash sources).
  const root = scratch("sz-0b-browser");
  writeFileSync(join(root, "package.json"), JSON.stringify({ exports: { "./browser": "./browser.js" } }));
  // Deliberately place files that a closure-walk would have read.
  writeFileSync(join(root, "browser.js"), "import { x } from './shared.js';\nconsole.log(x);\n");
  writeFileSync(join(root, "shared.js"), "export const x = 1;\n");
  const calls = [];
  const reader = (p) => { calls.push(p); return readFileSync(p, "utf8"); };
  const out = referenceBrowserSizes(root, reader);
  assert.equal(out.entry, "./browser.js");
  assert.equal(calls.length, 1);
  assert.ok(calls[0].endsWith("package.json"), calls[0]);
  assert.deepEqual(Object.keys(out).sort(), ["entry"]); // no files/raw/gzip
  // The entry resolves but no import/export parsing happens (clean room).
  const src = readFileSync(join(repoRoot, "bench", "fetch-engines.mjs"), "utf8");
  assert.ok(!src.includes("staticImportSpecifiers"));
  assert.ok(!src.includes("browserFiles"));
});

test("the summary lists open breaches with values and the ratio to just-bash", () => {
  const at = { M1: { ours: 20, base: 20, ref: 118.8 }, M2: { ours: 0.236, base: 0.237, ref: 0.314 }, M3a: { ours: 0.03, base: 0.03, ref: 0.35 }, M1c: { ours: 1.1, base: 1.0, ref: 8.2 } };
  const verdict = (v, ratio) => ({ verdict: v, ratio });
  const openBreaches = [{ metric: "M2", ours: 0.236, base: 0.237, ref: 0.314, ratio: 0.236 / 0.314, ratioCap: 0.54, absolute: 0.2 }];
  const md = renderMarkdown({ judgesFrom: "base judges x", attempt: 1, verdict: "pass", metrics: at,
    decision: { metrics: { M1: verdict("pass", 0.17), M2: verdict("open breach", 0.752), M3a: verdict("pass", 0.09), M1c: verdict("pass", 0.18) } },
    openBreaches, sizes: { totalRaw: 1, totalGzip: 1, files: 1, browserEntry: "./b.js" },
    names: { ours: { via: "getCommandNames()", count: 12 }, ref: { via: "getCommandNames()", count: 85 } },
    ownerNotices: [], baseline: { M1c: {} } }, { METRICS });
  assert.match(md, /Open breaches \(G1 must close\):/);
  assert.match(md, /M2: ours 0\.236 vs base 0\.237, ref 0\.314, ratio to just-bash 0\.752/);
  assert.match(md, /browser entry \.\/b\.js \(from package\.json metadata only\)/);
  assert.ok(!md.includes("browserFiles"));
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

test("M1c times the FIRST exec: after import and new Bash(), after zero prior execs", () => {
  const m1cSingle = m1cSingleProgram(JSON.stringify("file:///entry.js"));
  assert.ok(m1cSingle.includes(JSON.stringify(M1C_SOURCE)));
  assert.ok(m1cSingle.includes("globalThis.gc")); // GC before timing
  assert.ok(m1cSingle.indexOf("globalThis.gc") < m1cSingle.indexOf(JSON.stringify(M1C_SOURCE)));
  // The RECORDED.M1c method: no exec runs before the timed one, so the timed
  // exec is the first (an echo warm-up would move just-bash into tiered code).
  assert.equal(m1cSingle.match(/\.exec\(/g).length, 1, m1cSingle);
  assert.ok(m1cSingle.indexOf("new Bash()") < m1cSingle.indexOf(".exec("));
  assert.equal(M1C_BYTES, 10);
  // M2/M3a: one in-isolate program warmed to the measure-l2 steady state.
  const m2 = warmInterleavedProgram([["ours", JSON.stringify("file:///ours.js")], ["ref", JSON.stringify("file:///ref.js")]], "M2");
  assert.ok(m2.includes("Bash_ours") && m2.includes("Bash_ref"));
  assert.ok(m2.includes("globalThis.gc"));
  assert.ok(m2.includes(`new Array(${MIN_ROUNDS})`) && MIN_ROUNDS >= 300);
  // Warm-up runs until BOTH 2 s and 1,000 calls are reached, per engine.
  assert.ok(m2.includes(`n < ${WARM_CALLS} || performance.now() - w < ${WARM_MS}`), m2);
  assert.equal((m2.match(/n < 1000/g) ?? []).length, 2); // once per engine
  assert.equal([WARM_MS, WARM_CALLS].join(), "2000,1000");
  // The seed is forwarded, so a retry does not replay the same order.
  const seeded = warmInterleavedProgram([["ours", JSON.stringify("file:///ours.js")]], "M3a", MIN_ROUNDS, 77);
  assert.ok(seeded.includes("let s = 77;"), seeded);
  assert.ok(!seeded.includes("let s = 1;"));
  assert.throws(() => warmInterleavedProgram([["ours", JSON.stringify("file:///o.js")]], "M2", 90), /rounds 90 < 300/);
  const m3a = warmInterleavedProgram([["ours", JSON.stringify("file:///ours.js")]], "M3a");
  assert.ok(m3a.includes('.exec("echo hi")'));
  // Dead code removed: no subprocess-per-sample helpers remain.
  const workSrc = readFileSync(join(repoRoot, "bench", "workloads.mjs"), "utf8");
  assert.ok(!workSrc.includes("warmSingleProgram"));
  assert.ok(!workSrc.includes("export function warmProgram"));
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

test("the throttled server serves wasm with its content type and blocks traversal", async () => {
  const root = scratch("sz-0b-server");
  writeFileSync(join(root, "a.js"), "console.log(1)");
  writeFileSync(join(root, "b.wasm"), Buffer.from([0, 0x61, 0x73, 0x6d]));
  const srv = await startThrottledServer(root);
  try {
    const js = await (await fetch(`${srv.url}/a.js`)).text();
    assert.equal(js, "console.log(1)");
    const res = await fetch(`${srv.url}/b.wasm`);
    assert.equal(res.headers.get("content-type"), "application/wasm");
    assert.equal(res.headers.get("access-control-allow-origin"), "*");
    const trav = await fetch(`${srv.url}/%2e%2e/secret.txt`);
    assert.ok(trav.status === 403 || trav.status === 404);
    const up = await fetch(`${srv.url}/..%2fsecret.txt`);
    assert.ok(up.status === 403 || up.status === 404);
  } finally { srv.close(); }
  const src = readFileSync(join(repoRoot, "bench", "browser-metrics.mjs"), "utf8");
  assert.ok(src.includes("Content-Type"));
  assert.ok(src.includes("__page.html")); // same-origin page, no data: URL
  assert.ok(!src.includes("data:text/html"));
  assert.ok(src.includes("EXCLUDED_PATHS")); // page and favicon excluded from bytes
  assert.ok(src.includes("resolveBrowserEntry")); // no hardcoded js/browser.js
  assert.ok(!src.includes('entryPath: "js/browser.js"'));
});
test("the runner stages entries through exports and interleaves warm sampling", () => {
  const src = readFileSync(join(repoRoot, "bench", "run.mjs"), "utf8");
  assert.ok(src.includes("resolveNodeEntry"));
  assert.ok(!src.includes('dist", "js", "index.js"')); // no hardcoded entry
  assert.ok(src.includes("measureWarmInterleaved"));
  assert.ok(src.includes("base = null") || src.includes("base: cur?.median ?? null"));
  assert.ok(!src.includes("browserFiles"));
  assert.ok(src.includes("assertEntryInside")); // containment
  assert.ok(src.includes("warmInterleavedProgram"));
  assert.ok(!src.includes("warmSingleProgram"));
});

test("entry containment blocks escapes and allows inside", () => {
  const root = scratch("sz-0b-entry");
  mkdirSync(join(root, "pkg"), { recursive: true });
  writeFileSync(join(root, "pkg", "a.js"), "x");
  writeFileSync(join(root, "escape.js"), "x");
  assert.doesNotThrow(() => assertEntryInside(join(root, "pkg"), "./a.js"));
  assert.throws(() => assertEntryInside(join(root, "pkg"), "../escape.js"), /does not resolve|escapes/);
  assert.throws(() => assertEntryInside(join(root, "pkg"), "/etc/passwd"), /escapes/);
  // A missing entry has no lexical fallback: it fails instead of matching a prefix.
  assert.throws(() => assertEntryInside(join(root, "pkg"), "./missing.js"), /does not resolve/);
  // `.` resolves to the installed root itself, which is not a file.
  assert.throws(() => assertEntryInside(join(root, "pkg"), "."), /not a file/);
  // A directory is not an entry: an extensionless specifier that resolves to a
  // directory (`./sub`, or `./foo` next to `foo/`) is rejected before any read.
  mkdirSync(join(root, "pkg", "sub"), { recursive: true });
  assert.throws(() => assertEntryInside(join(root, "pkg"), "./sub"), /not a regular file/);
  // A dangling symlink pointing outside the package is not accepted either.
  symlinkSync(join(root, "nowhere.js"), join(root, "pkg", "dangling.js"));
  assert.throws(() => assertEntryInside(join(root, "pkg"), "./dangling.js"), /does not resolve/);
  assert.throws(() => assertEntryInside(join(root, "no-such-pkg"), "./a.js"), /does not exist/);
});

test("the bench header documents the errors-not-fraud threat model", () => {
  const yml = readFileSync(join(repoRoot, ".github", "workflows", "bench.yml"), "utf8");
  assert.match(yml, /ERRORS, not FRAUD/);
  assert.ok(yml.includes("build.rs") && yml.includes("Cargo.toml") && yml.includes(".cargo"));
  assert.ok(yml.includes("CODEOWNERS"));
  // BRANCH.md is worktree metadata removed before merge: check it only if present.
  const branchPath = join(repoRoot, "BRANCH.md");
  if (!existsSync(branchPath)) return;
  const branch = readFileSync(branchPath, "utf8");
  assert.ok(!branch.includes("Carbon") && !branch.includes("subagent") && !branch.includes("agent"), "no model names");
  assert.match(branch, /external review/);
});

test("an unusable browser entry is reported, never a failure", () => {
  const root = scratch("sz-0b-locate");
  const engines = join(root, "engines");
  const pkgRoot = join(engines, "ours", "consumer", "node_modules", "@sentropic", "bash");
  assert.equal(locateOurs(engines).status, "follow-up"); // not staged is never a failure
  mkdirSync(pkgRoot, { recursive: true });
  writeFileSync(join(pkgRoot, "package.json"), JSON.stringify({ name: "@sentropic/bash" }));
  assert.match(locateOurs(engines).reason, /names no browser entry/);
  // Metadata names the entry but the tarball did not ship it.
  writeFileSync(join(pkgRoot, "package.json"), JSON.stringify({ exports: { "./browser": "./browser.js" } }));
  assert.match(locateOurs(engines).reason, /unusable/);
  // A working entry resolves; one escaping the package root does not.
  writeFileSync(join(pkgRoot, "browser.js"), "export const Bash = 1;\n");
  assert.equal(locateOurs(engines).entryPath, "browser.js");
  writeFileSync(join(pkgRoot, "package.json"), JSON.stringify({ exports: { "./browser": "../../outside.js" } }));
  writeFileSync(join(engines, "outside.js"), "x");
  assert.match(locateOurs(engines).reason, /unusable/);
  // A directory is not an entry: it is reported, not read as a module.
  mkdirSync(join(pkgRoot, "sub"), { recursive: true });
  writeFileSync(join(pkgRoot, "package.json"), JSON.stringify({ exports: { "./browser": "./sub" } }));
  assert.match(locateOurs(engines).reason, /not a regular file/);
  writeFileSync(join(pkgRoot, "package.json"), "{not json"); // unreadable metadata reports a reason
  assert.match(locateOurs(engines).reason, /unreadable/);
});

test("the browser probe reports measured, mismatch or follow-up and never a verdict", () => {
  const at = { ok: true, tCold: 42, tImport: 30, tExec: 12 };
  assert.equal(browserProbeStatus(at), "measured");
  assert.equal(browserProbeStatus({ ok: false, status: "mismatch" }), "mismatch");
  assert.equal(browserProbeStatus({ status: "follow-up", reason: "no headless Chrome" }), "follow-up");
  assert.equal(browserProbeStatus(undefined), "follow-up"); // a run that threw is not a measurement
  const report = browserReport({ m1b: { ...at, status: "measured" } });
  assert.equal(report.gating, false);
  assert.match(report.note, /info only, not gating/);
  assert.equal(report.M1b.status, "measured");
  // The CLI can only exit 0: no gate, no exit 1 on a mismatch.
  const src = readFileSync(join(repoRoot, "bench", "browser-metrics.mjs"), "utf8");
  assert.ok(!src.includes("process.exit(1)"));
  assert.match(src, /browserProbeStatus/);
});

test("the served bytes are what the page pulled, minus page and favicon", () => {
  // Only the wire counts: the synthetic page and the implicit favicon probe are
  // dropped; a 404 chunk and a query URL stay in the total (nothing is
  // predicted from disk, so no asset scan can disagree with the page).
  const requests = [
    { path: "/__page.html", bytes: 999 }, { path: "/favicon.ico", bytes: 888 },
    { path: "/browser.js", bytes: 120 }, { path: "/chunk.js?v=1", bytes: 40 },
  ];
  const served = requests.filter((r) => !EXCLUDED_PATHS.has(r.path));
  assert.deepEqual(served.map((r) => r.path), ["/browser.js", "/chunk.js?v=1"]);
  assert.equal(served.reduce((a, r) => a + r.bytes, 0), 160);
  const src = readFileSync(join(repoRoot, "bench", "browser-metrics.mjs"), "utf8");
  assert.match(src, /assertInside\(pkgRoot, browser/); // containment, same rule as the runner
  assert.match(src, /!EXCLUDED_PATHS\.has\(r\.path\)\);/); // page and favicon excluded
  // The clean room: no asset scan, no byte prediction, no import parsing.
  for (const dead of ["packageAssets", "expectedBytes", "bytesEqual", "scanImports", "existsSync(resolve(join(root"]) {
    assert.ok(!src.includes(dead), dead);
  }
  assert.match(src, /parseBenchArgs/); // the runner's strict parser, not a bespoke loop
  assert.ok(!src.includes('indexOf("--out")'));
});
