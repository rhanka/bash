import assert from "node:assert/strict";
import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { setTimeout } from "node:timers/promises";
import { pathToFileURL } from "node:url";
import { brotliCompressSync, gzipSync } from "node:zlib";
import { repoRoot, run, walk } from "../lib.mjs";
import { assertReleaseSnapshot, defaultReleasePaths, releaseSnapshot } from "./ci.mjs";
import { assertUninstrumented, buildPilot } from "./pilot-build.mjs";
import { createPilotServer } from "./server.mjs";
import { resolveStageDir } from "./stage.mjs";
import { BUDGETS, pairOrder, RUN_COUNT, SAMPLE_COUNT } from "./timing.mjs";
import viteConfig from "./vite/vite.config.mjs";

const ARMS = ["control", "pilot"];
const PROFILE = { installedRepeat: "none", compiledFreshStore: "none", warmHttpNewRealm: "legacy-20ms", cold4g: "4g-80ms" };
const STDOUT = { echo: "hi\n", grep: "2\n", jq: "2\n", yq: "2\n" };
const TIMEOUT = 45_000;
const DIAGNOSTIC_ENTRIES = 20;
const DIAGNOSTIC_STRING_LENGTH = 500;

export function newEvidence(buildSha, seed) {
  return { engine: "chromium", browserVersion: null, buildSha, seed,
    instrumentationAbsent: false, defaultReleaseUnchanged: false, runs: [] };
}

export async function collectRun(run, seed, measure) {
  for (const [cohort, commands] of Object.entries(BUDGETS)) {
    run.cohorts[cohort] = {};
    for (const command of Object.keys(commands)) {
      const series = { control: [], pilot: [] };
      run.cohorts[cohort][command] = series;
      for (const { index, first } of pairOrder(SAMPLE_COUNT, seed)) {
        for (const arm of [first, ...ARMS.filter((arm) => arm !== first)]) {
          const ms = await measure({ cohort, command, arm, index, profile: PROFILE[cohort] });
          assert.ok(Number.isFinite(ms) && ms >= 0, `Invalid timing for ${arm}/${cohort}/${command}`);
          series[arm].push(ms);
        }
      }
    }
  }
}

export function compressedAsset(bytes, contentType) {
  return {
    body: gzipSync(bytes, { level: 9 }), brotliBytes: brotliCompressSync(bytes).length,
    contentType, contentEncoding: "gzip", cacheControl: "public, max-age=31536000, immutable",
  };
}

export function graphSizes(files, eager, total) {
  for (const path of eager) assert.ok(total.has(path), `Eager asset absent from the full graph: ${path}`);
  const sizes = { gzip: { eagerBytes: 0, totalBytes: 0 }, brotli: { eagerBytes: 0, totalBytes: 0 } };
  for (const path of total) {
    const asset = files.get(path);
    assert.ok(asset, `Unbuilt network asset: ${path}`);
    sizes.gzip.totalBytes += asset.body.length;
    sizes.brotli.totalBytes += asset.brotliBytes;
    if (eager.has(path)) {
      sizes.gzip.eagerBytes += asset.body.length;
      sizes.brotli.eagerBytes += asset.brotliBytes;
    }
  }
  return sizes;
}

function persist(path, evidence) {
  mkdirSync(dirname(path), { recursive: true });
  const pending = `${path}.partial`;
  writeFileSync(pending, JSON.stringify(evidence, null, 2) + "\n");
  renameSync(pending, path);
}

function contentType(name) {
  if (name.endsWith(".wasm")) return "application/wasm";
  if (name.endsWith(".js")) return "text/javascript; charset=utf-8";
  if (name.endsWith(".html")) return "text/html; charset=utf-8";
  throw new Error(`Unexpected Vite asset: ${name}`);
}

async function buildFixtures(build, entries, stage) {
  const files = new Map();
  for (const arm of ARMS) {
    const outDir = join(stage, "vite", arm);
    const base = `/${arm}/`;
    await build({
      ...viteConfig, configFile: false, root: join(repoRoot, "tools/lazy/vite"), base,
      cacheDir: join(stage, "vite-cache", arm), envDir: false,
      resolve: { alias: { "@sentropic/bash/browser": entries[arm] } },
      build: { ...viteConfig.build, outDir, sourcemap: false, emptyOutDir: true },
    });
    const assets = walk(outDir).map((file) => [base + relative(outDir, file), readFileSync(file)]);
    assertUninstrumented(assets, { control: arm === "control" });
    const wasm = assets.filter(([name]) => name.endsWith(".wasm"));
    const expected = arm === "control" ? ["kernel.core"] : ["primary", "m-jq", "m-yq"];
    assert.equal(wasm.length, expected.length, `Wrong Wasm asset count in ${arm} Vite build`);
    for (const prefix of expected) {
      const asset = wasm.find(([name]) => name.includes(`/assets/${prefix}-`));
      assert.ok(asset, `Vite omitted ${arm}/${prefix}.wasm`);
      const source = join(dirname(entries[arm]), arm === "control" ? "kernel" : "split", `${prefix}.wasm`);
      assert.ok(asset[1].equals(readFileSync(source)), `Vite changed ${arm}/${prefix}.wasm`);
    }
    for (const [name, bytes] of assets) files.set(name, compressedAsset(bytes, contentType(name)));
  }
  return files;
}

function assertResult(run, arm, name, result) {
  if (Number.isInteger(result?.exitCode) && result.exitCode !== 0) run.nonzeroSubprocesses++;
  const expected = { stdout: STDOUT[name], stderr: "", exitCode: 0 };
  assert.deepEqual(result, expected, `${arm} ${name} oracle mismatch`);
}

async function withTimeout(operation) {
  const controller = new AbortController();
  try {
    return await Promise.race([operation(), setTimeout(TIMEOUT, undefined, { signal: controller.signal }).then(() => {
      const error = new Error("Browser sample deadline exceeded");
      error.name = "TimeoutError";
      throw error;
    })]);
  } finally {
    controller.abort();
  }
}

function completedRequests(server, since, arm) {
  const requests = server.log.slice(since).filter(({ path }) => path !== "/favicon.ico");
  for (const { path, status, finishedAt } of requests) {
    assert.ok(path.startsWith(`/${arm}/`) && status === 200 && finishedAt !== null,
      `Unexpected ${arm} HTTP request ${path} (${status})`);
  }
  return new Set(requests.map(({ path }) => path));
}

function limitDiagnosticString(value) {
  return typeof value === "string" ? value.slice(0, DIAGNOSTIC_STRING_LENGTH) : value;
}

async function withPageDiagnostics(page, url, server, since, operation) {
  const pageErrors = [];
  const consoleMessages = [];
  const failedRequests = [];
  const { promise: pageError, reject } = Promise.withResolvers();
  const listeners = {
    pageerror(error) {
      if (pageErrors.length < DIAGNOSTIC_ENTRIES) pageErrors.push(limitDiagnosticString(String(error)));
      reject(error);
    },
    console(message) {
      const type = message.type();
      if (consoleMessages.length < DIAGNOSTIC_ENTRIES && (type === "error" || type === "warning")) {
        consoleMessages.push({ type, text: limitDiagnosticString(message.text()) });
      }
    },
    requestfailed(request) {
      if (failedRequests.length < DIAGNOSTIC_ENTRIES) {
        failedRequests.push({ url: limitDiagnosticString(request.url()),
          errorText: limitDiagnosticString(request.failure()?.errorText ?? null) });
      }
    },
  };
  for (const [event, listener] of Object.entries(listeners)) page.on(event, listener);
  // Race each step so a page error also prevents subsequent Playwright calls.
  const waitFor = (step) => Promise.race([pageError, Promise.resolve().then(step)]);
  try {
    return await operation(waitFor);
  } catch (error) {
    const requests = server.log.slice(since).slice(-DIAGNOSTIC_ENTRIES).map((entry) =>
      Object.fromEntries(Object.entries(entry).map(([key, value]) => [key, limitDiagnosticString(value)])));
    const diagnostics = { url: limitDiagnosticString(url), pageErrors, consoleMessages, failedRequests, requests };
    const failure = new Error(`${limitDiagnosticString(error.message)}\nChromium diagnostics: ${JSON.stringify(diagnostics)}`,
      { cause: error });
    failure.name = error.name;
    throw failure;
  } finally {
    for (const [event, listener] of Object.entries(listeners)) page.off(event, listener);
  }
}

export async function trip(context, url, server, since, { expectWorker = false } = {}) {
  const page = await context.newPage();
  try {
    return await withPageDiagnostics(page, url, server, since, async (waitFor) => {
      await waitFor(() => page.goto(url, { waitUntil: "commit", timeout: TIMEOUT }));
      const handle = await waitFor(() => page.waitForFunction(() => window.__pilotResult, undefined, { timeout: TIMEOUT }));
      const result = await waitFor(() => handle.jsonValue());
      if (result?.error) throw new Error(result.error);
      if (result?.worker?.error || (expectWorker && !result?.worker?.commands)) {
        throw new Error(`Worker failed: ${result?.worker?.error ?? "missing result"}`);
      }
      return result;
    });
  } finally {
    await page.close();
  }
}

async function samplePage(page, url, server, since, command, cohort, { navigate = false } = {}) {
  return withPageDiagnostics(page, url, server, since, async (waitFor) => {
    if (navigate) await waitFor(() => page.goto(url, { timeout: TIMEOUT }));
    return withTimeout(() => waitFor(() => page.evaluate(
      ({ command, cohort }) => window.__pilot.sample(command, cohort), { command, cohort })));
  });
}

async function checkSmoke(context, server, arm, phase, run) {
  console.log(`Chromium smoke: ${arm}/${phase}`);
  const start = performance.now();
  const since = server.log.length;
  let result;
  try {
    result = await trip(context, `${server.url}/${arm}/index.html#${phase}`, server, since, { expectWorker: true });
  } catch (error) {
    run.skippedWorkers++;
    throw error;
  }
  for (const name of phase === "eager" ? ["echo", "grep"] : Object.keys(STDOUT)) {
    assertResult(run, arm, name, result.commands?.[name]);
    assertResult(run, arm, name, result.worker.commands[name]);
  }
  const requests = completedRequests(server, since, arm);
  console.log(`Chromium smoke: ${arm}/${phase} complete (${requests.size} requests, ${Math.round(performance.now() - start)} ms)`);
  return requests;
}

async function measureGraph(browser, server, files, arm, run) {
  const context = await browser.newContext({ serviceWorkers: "block" });
  try {
    const eager = await checkSmoke(context, server, arm, "eager", run);
    const smoke = await checkSmoke(context, server, arm, "smoke", run);
    const total = new Set([...files.keys()].filter((name) => name.startsWith(`/${arm}/`)));
    assert.equal([...eager].filter((path) => path.endsWith(".wasm")).length, 1, `${arm} eager Wasm graph`);
    for (const path of total) {
      if (path.endsWith(".wasm")) assert.ok(eager.has(path) || smoke.has(path), `Unexercised Wasm asset: ${path}`);
    }
    return graphSizes(files, eager, total);
  } finally {
    await context.close();
  }
}

async function browserRun(browser, files, servers, run, seed) {
  const reuse = new Map();

  try {
    for (const arm of ARMS) run.sizes[arm] = await measureGraph(browser, servers.none, files, arm, run);
    await collectRun(run, seed, async ({ cohort, command, arm, profile }) => {
      const server = servers[profile];
      const url = `${server.url}/${arm}/index.html`;
      const key = `${cohort}/${command}/${arm}`;
      let session = reuse.get(key);
      try {
        if (cohort === "cold4g") {
          const context = await browser.newContext({ serviceWorkers: "block" });
          try {
            const since = server.log.length;
            const result = await trip(context, `${url}#${command}`, server, since);
            assertResult(run, arm, command, result?.result);
            const requests = completedRequests(server, since, arm);
            const kernels = [...requests].filter((path) => path.endsWith(".wasm"));
            const expected = arm === "control" ? ["kernel.core"] :
              command === "jq" ? ["primary", "m-jq"] : ["primary", "m-jq", "m-yq"];
            assert.equal(kernels.length, expected.length, `${arm}/${command} cold Wasm graph`);
            for (const prefix of expected) assert.ok(kernels.some((path) => path.includes(`/assets/${prefix}-`)));
            return result.ms;
          } finally {
            await context.close();
          }
        }
        if (!session) {
          session = { context: await browser.newContext({ serviceWorkers: "block" }) };
          reuse.set(key, session);
          if (cohort === "warmHttpNewRealm") {
            await checkSmoke(session.context, server, arm, "smoke", run);
          } else {
            const since = server.log.length;
            session.page = await session.context.newPage();
            const primed = await samplePage(session.page, url, server, since, command, cohort, { navigate: true });
            assertResult(run, arm, command, primed.result);
          }
        }
        const since = server.log.length;
        const result = cohort === "warmHttpNewRealm" ? await trip(session.context, `${url}#${command}`, server, since)
          : await samplePage(session.page, url, server, since, command, cohort);
        assertResult(run, arm, command, result?.result);
        assert.equal(completedRequests(server, since, arm).size, 0, `Unexpected HTTP cache miss for ${arm}/${cohort}`);
        return result.ms;
      } catch (error) {
        error.message = `${arm}/${cohort}/${command}: ${error.message}`;
        throw error;
      }
    });
  } finally {
    for (const { context } of reuse.values()) await context.close();
  }
}

async function main() {
  assert.equal(process.env.GITHUB_ACTIONS, "true", "The Chromium pilot builds and runs in GitHub Actions");
  assert.equal(process.env.GITHUB_EVENT_NAME, "workflow_dispatch");
  const stage = resolveStageDir("tmp/lazy-pilot-ci");
  const path = join(stage, "evidence.json");
  const seed = Number(process.env.PILOT_SEED);
  const evidence = newEvidence(process.env.GITHUB_SHA, seed);
  const servers = {};
  const workspaceSnapshot = releaseSnapshot(repoRoot, ["package-lock.json", ...defaultReleasePaths(repoRoot)]);
  const base = join(stage, "base");
  const current = join(stage, "current");
  let built;
  persist(path, evidence);
  try {
    assert.match(process.env.PILOT_SEED, /^[+-]?\d+$/);
    assert.ok(Number.isSafeInteger(seed) && Number.isSafeInteger(seed + RUN_COUNT - 1), "Pilot seed is out of range");
    assert.match(evidence.buildSha, /^[a-f0-9]{40}$/);
    assert.equal(evidence.buildSha, run("git", ["rev-parse", "HEAD"], { cwd: repoRoot }).trim());
    const deps = resolveStageDir("tmp/lazy-pilot-deps");
    const { build } = await import(pathToFileURL(join(deps, "node_modules/vite/dist/node/index.js")));
    const { chromium } = await import(pathToFileURL(join(deps, "node_modules/playwright/index.mjs")));
    built = await buildPilot(stage, base, current);
    const files = await buildFixtures(build, built.entries, stage);
    evidence.instrumentationAbsent = true;
    for (const profile of new Set(Object.values(PROFILE))) {
      servers[profile] = await createPilotServer({ files, profile });
    }
    for (let index = 0; index < RUN_COUNT; index++) {
      console.log(`Chromium pilot run ${index + 1}/${RUN_COUNT}`);
      const run = { sizes: {}, cohorts: {}, skippedWorkers: 0, timeouts: 0, nonzeroSubprocesses: 0,
        validControl: false, oracleMatches: false };
      evidence.runs.push(run);
      let browser;
      try {
        browser = await chromium.launch({ headless: true });
        assert.equal(browser.browserType().name(), evidence.engine);
        evidence.browserVersion ??= browser.version();
        assert.equal(browser.version(), evidence.browserVersion);
        await browserRun(browser, files, servers, run, seed + index);
        run.validControl = true;
        run.oracleMatches = true;
      } catch (error) {
        if (error.name === "TimeoutError" || error.cause?.name === "TimeoutError") run.timeouts++;
        run.error = error.message;
        throw error;
      } finally {
        await browser?.close();
        persist(path, evidence);
      }
    }
  } catch (error) {
    evidence.error = error.message;
    throw error;
  } finally {
    try {
      for (const server of Object.values(servers)) await server.close();
      assertReleaseSnapshot(repoRoot, workspaceSnapshot);
      if (built) {
        assertReleaseSnapshot(base, built.baseline);
        assertReleaseSnapshot(current, built.currentSnapshot);
        evidence.defaultReleaseUnchanged = true;
      }
    } finally {
      persist(path, evidence);
    }
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main().catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
}
