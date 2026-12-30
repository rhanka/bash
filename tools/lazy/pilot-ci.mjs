import assert from "node:assert/strict";
import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { setTimeout } from "node:timers/promises";
import { pathToFileURL } from "node:url";
import { brotliCompressSync, gunzipSync, gzipSync } from "node:zlib";
import { repoRoot, run, walk } from "../lib.mjs";
import { assertReleaseSnapshot, defaultReleasePaths, releaseSnapshot } from "./ci.mjs";
import { assertUninstrumented, buildPilot } from "./pilot-build.mjs";
import { createPilotServer } from "./server.mjs";
import { resolveStageDir } from "./stage.mjs";
import { BUDGETS, pairOrder, RUN_COUNT, SAMPLE_COUNT, summarizeCohort } from "./timing.mjs";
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

function byteSizes(bytes) {
  return {
    rawBytes: Buffer.byteLength(bytes), gzipBytes: gzipSync(bytes, { level: 9 }).length,
    brotliBytes: brotliCompressSync(bytes).length,
  };
}

/** Measure the generated JSON literal and its sections as standalone payloads. */
export function manifestBreakdown(entrySource) {
  const literal = entrySource.match(/^const manifest = ([^\n]+);$/m)?.[1];
  assert.ok(literal, "Missing generated browser manifest literal");
  const { assets, installer } = JSON.parse(literal);
  const size = (value) => byteSizes(JSON.stringify(value));
  const list = (entries) => ({ count: entries.length, ...size(entries) });
  const { groups, ...installerMetadata } = installer;
  return {
    ...byteSizes(literal),
    assets: Object.fromEntries(Object.entries(assets).map(([name, asset]) => {
      const { imports, exports, ...metadata } = asset;
      return [name, { total: size(asset), imports: list(imports), exports: list(exports),
        metadata: { ...size(metadata), dependenciesCount: metadata.dependencies.length } }];
    })),
    installer: {
      total: size(installer),
      groupsCount: groups.length,
      metadata: size(installerMetadata),
      groups: groups.map((group) => {
        const { id, slots, dependsOn, ...metadata } = group;
        return { id, total: size(group), slots: list(slots),
          metadata: { ...size({ id, dependsOn, ...metadata }), dependsOnCount: dependsOn.length } };
      }),
    },
  };
}

/** Report the same compressed payload sizes used by graphSizes. */
export function assetBreakdown(files) {
  const paths = [...files.keys()].sort();
  return Object.fromEntries(ARMS.map((arm) => [arm, paths.filter((path) => path.startsWith(`/${arm}/`))
    .map((path) => {
      const { rawBytes, body, brotliBytes } = files.get(path);
      return { path, rawBytes, gzipBytes: body.length, brotliBytes };
    })]));
}

export function compressedAsset(bytes, contentType) {
  return {
    rawBytes: Buffer.byteLength(bytes), body: gzipSync(bytes, { level: 9 }),
    brotliBytes: brotliCompressSync(bytes).length,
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

// Serialized by Playwright and run in a fresh page before the fixture imports.
function installProfiler() {
  const profile = { moduleEvalMs: null, fetch: [], sha256: [], compileStreaming: [], compile: [],
    instantiate: [], instance: [], imports: [], exports: [], streamPull: [], tee: [], tableRead: [] };
  window.__pilotProfile = profile;
  const now = performance.now.bind(performance);
  let pilot;
  Object.defineProperty(window, "__pilot", {
    configurable: true,
    enumerable: true,
    get: () => pilot,
    set(value) {
      profile.moduleEvalMs ??= now();
      pilot = value;
    },
  });

  // Observe settlement while returning the original promise (and Response).
  function observe(promise, record) {
    promise.then(record, () => {});
  }
  function wrapAsync(owner, name, calls, fields, finish) {
    const original = owner[name];
    owner[name] = function (...args) {
      const call = fields(...args);
      const startMs = now();
      const pending = Reflect.apply(original, this, args);
      if (call) {
        call.startMs = startMs;
        calls.push(call);
        observe(pending, (value) => {
          call.ms = now() - startMs;
          finish?.(call, value);
        });
      }
      return pending;
    };
  }

  const bodyUrls = new WeakMap();
  wrapAsync(window, "fetch", profile.fetch,
    (input, options) => input instanceof Request
      ? { url: input.url, hasIntegrity: Boolean(input.integrity) }
      : { url: String(input), hasIntegrity: Boolean(options?.integrity) },
    (call, response) => {
      call.status = response.status;
      call.hasUrl = Boolean(response.url);
      call.headersMs = call.ms;
      delete call.ms;
      if (response.body && response.url) bodyUrls.set(response.body, response.url);
    });
  wrapAsync(SubtleCrypto.prototype, "digest", profile.sha256, (algorithm, data) => {
    const name = typeof algorithm === "string" ? algorithm : algorithm.name;
    return name.toUpperCase() === "SHA-256" ? { bytes: data.byteLength } : null;
  });

  // The verifier locks the fetched body's reader and constructs its bounded stream
  // in the same synchronous call. Carry that URL through the tee as a separate field.
  const streamUrls = new WeakMap();
  const getReader = ReadableStream.prototype.getReader;
  let upstream;
  ReadableStream.prototype.getReader = function (...args) {
    const reader = Reflect.apply(getReader, this, args);
    const url = bodyUrls.get(this);
    if (url) {
      const source = { url };
      upstream = source;
      queueMicrotask(() => { if (upstream === source) upstream = undefined; });
    }
    return reader;
  };
  window.ReadableStream = new Proxy(ReadableStream, {
    construct(target, args, newTarget) {
      const [source, strategy] = args;
      if (!upstream || typeof source?.pull !== "function") return Reflect.construct(target, args, newTarget);
      const { url } = upstream;
      upstream = undefined;
      const pulls = { url, count: 0, ms: 0 };
      const stream = Reflect.construct(target, [{
        ...source,
        pull(controller) {
          const start = now();
          pulls.startMs ??= start;
          pulls.count++;
          const pending = source.pull(controller);
          observe(pending, () => {
            pulls.endMs = now();
            pulls.ms += pulls.endMs - start;
          });
          return pending;
        },
      }, strategy], newTarget);
      profile.streamPull.push(pulls);
      streamUrls.set(stream, url);
      return stream;
    },
  });
  const tee = ReadableStream.prototype.tee;
  ReadableStream.prototype.tee = function (...args) {
    const startMs = now();
    const branches = Reflect.apply(tee, this, args);
    const ms = now() - startMs;
    const url = streamUrls.get(this);
    if (url) for (const branch of branches) streamUrls.set(branch, url);
    profile.tee.push({ startMs, ms, url });
    return branches;
  };

  const moduleAssets = new WeakMap();
  const rememberModule = (call, module) => {
    if (call.assetUrl) moduleAssets.set(module, call.assetUrl);
  };
  const streaming = WebAssembly.compileStreaming;
  WebAssembly.compileStreaming = function (arg, ...options) {
    const startMs = now();
    const pending = Reflect.apply(streaming, this, [arg, ...options]);
    const call = { startMs, kind: arg instanceof Response ? "response" : "promise",
      hasResponseUrl: false, responseUrl: null };
    const recordResponse = (response) => {
      if (!(response instanceof Response)) return;
      call.responseUrl = response.url;
      call.hasResponseUrl = Boolean(response.url);
      call.assetUrl = response.url || streamUrls.get(response.body);
    };
    if (arg instanceof Response) recordResponse(arg);
    else observe(Promise.resolve(arg), recordResponse);
    profile.compileStreaming.push(call);
    observe(pending, (module) => {
      call.ms = now() - startMs;
      rememberModule(call, module);
    });
    return pending;
  };
  wrapAsync(WebAssembly, "compile", profile.compile, (bytes) => ({ bytes: bytes.byteLength }));
  const instanceFields = (arg) => arg instanceof WebAssembly.Module
    ? { argKind: "module", assetUrl: moduleAssets.get(arg) } : { argKind: "bytes", bytes: arg.byteLength };
  wrapAsync(WebAssembly, "instantiate", profile.instantiate, instanceFields);

  let tablePass;
  WebAssembly.Instance = new Proxy(WebAssembly.Instance, {
    construct(target, args, newTarget) {
      tablePass = undefined;
      const fields = instanceFields(args[0]);
      const startMs = now();
      const instance = Reflect.construct(target, args, newTarget);
      profile.instance.push({ ...fields, startMs, ms: now() - startMs });
      return instance;
    },
  });
  for (const name of ["imports", "exports"]) {
    const original = WebAssembly.Module[name];
    WebAssembly.Module[name] = function (module) {
      const startMs = now();
      const entries = Reflect.apply(original, this, [module]);
      profile[name].push({ startMs, ms: now() - startMs, entries: entries.length,
        assetUrl: moduleAssets.get(module) });
      return entries;
    };
  }

  // A sequential pass spans the installer work between table reads as well as the reads.
  const tableGet = WebAssembly.Table.prototype.get;
  let table;
  let lastIndex;
  WebAssembly.Table.prototype.get = function (index) {
    if (!tablePass || table !== this || index !== lastIndex + 1) {
      table = this;
      tablePass = { startMs: now(), ms: 0, count: 0 };
      profile.tableRead.push(tablePass);
    }
    lastIndex = index;
    const value = Reflect.apply(tableGet, this, [index]);
    tablePass.count++;
    tablePass.ms = now() - tablePass.startMs;
    return value;
  };
}

export async function trip(context, url, server, since, { expectWorker = false, instrument = false } = {}) {
  const page = await context.newPage();
  try {
    return await withPageDiagnostics(page, url, server, since, async (waitFor) => {
      if (instrument) await waitFor(() => page.addInitScript(installProfiler));
      await waitFor(() => page.goto(url, { waitUntil: "commit", timeout: TIMEOUT }));
      const handle = await waitFor(() => page.waitForFunction(() => window.__pilotResult, undefined, { timeout: TIMEOUT }));
      const result = await waitFor(() => handle.jsonValue());
      if (result?.error) throw new Error(result.error);
      if (result?.worker?.error || (expectWorker && !result?.worker?.commands)) {
        throw new Error(`Worker failed: ${result?.worker?.error ?? "missing result"}`);
      }
      if (instrument) result.profile = await waitFor(() => page.evaluate(() => window.__pilotProfile));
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

function timedCalls(calls, duration = "ms") {
  return { count: calls.length, totalMs: calls.reduce((sum, call) => sum + call[duration], 0), calls };
}

function summarizeProfileSample(index, { ms, profile }) {
  const sample = { index, endToEndMs: ms };
  if (!profile) return sample;
  assert.ok(Number.isFinite(profile.moduleEvalMs) && profile.moduleEvalMs <= ms, "Missing fixture evaluation time");
  sample.moduleEvalMs = profile.moduleEvalMs;
  for (const [phase, calls] of Object.entries(profile)) {
    if (phase !== "moduleEvalMs") sample[phase] = timedCalls(calls, phase === "fetch" ? "headersMs" : "ms");
  }
  sample.sha256.totalBytes = profile.sha256.reduce((sum, call) => sum + call.bytes, 0);
  return sample;
}

async function profileIntegrityFaults(browser, files) {
  const assetPath = (stem) => [...files.keys()].find((path) =>
    path.startsWith(`/pilot/assets/${stem}-`) && path.endsWith(".wasm"));
  const jqPath = assetPath("m-jq");
  const yqPath = assetPath("m-yq");
  assert.ok(jqPath && yqPath, "Missing pilot assets for SRI fault checks");
  const jq = files.get(jqPath);
  const rawJq = { body: gunzipSync(jq.body), contentType: jq.contentType };
  const replaced = { ...files.get(yqPath), cacheControl: "no-store" };
  const rawYq = gunzipSync(replaced.body);
  // Match the expected decoded length with a custom section so Web Crypto
  // has to reject the replacement after the bounded reader reaches EOF.
  const fallbackBody = Buffer.alloc(rawJq.body.length);
  const sectionBytes = fallbackBody.length - rawYq.length - 6;
  assert.ok(sectionBytes > 0, "Expected space for a custom section in the fallback fixture");
  rawYq.copy(fallbackBody);
  for (let index = 0; index < 5; index++) {
    const bits = (sectionBytes >>> (7 * index)) & 0x7f;
    fallbackBody[rawYq.length + 1 + index] = bits | (index === 4 ? 0 : 0x80);
  }
  assert.ok(WebAssembly.validate(fallbackBody), "Invalid padded replacement fixture");
  const faults = [];
  for (const [kind, asset] of [
    ["corrupt", { ...rawJq, fault: "corrupt" }],
    ["truncated", { ...rawJq, fault: "truncated" }],
    ["replaced", replaced],
    ["unsupported", jq],
    ["unsupportedFallback", { ...replaced, body: gzipSync(fallbackBody) }],
  ]) {
    const server = await createPilotServer({ files: new Map(files).set(jqPath, asset) });
    const url = `${server.url}/pilot/index.html`;
    try {
      const context = await browser.newContext({ serviceWorkers: "block" });
      try {
        const page = await context.newPage();
        await page.addInitScript(installProfiler);
        const native = !kind.startsWith("unsupported");
        if (!native) await page.addInitScript((removeSubtle) => {
          delete Request.prototype.integrity;
          if (removeSubtle) Object.defineProperty(crypto, "subtle", { value: undefined });
        }, kind === "unsupported");
        const result = await withPageDiagnostics(page, url, server, 0, async (waitFor) => {
          await waitFor(() => page.goto(url, { timeout: TIMEOUT }));
          return withTimeout(() => waitFor(() => page.evaluate(async (unavailable) => {
            if (!unavailable) {
              // Prove the primary loads and record the verification path before testing the side module.
              const { result } = await window.__pilot.sample("echo", "navigation");
              if (result.stdout !== "hi\n" || result.exitCode !== 0) throw new Error("Primary smoke failed");
            }
            let rejected = false;
            let errorName = null;
            let errorMessage = null;
            try {
              await window.__pilot.sample("jq", "compiledFreshStore");
            } catch (error) {
              rejected = true;
              errorName = error.name;
              errorMessage = error.message;
            }
            return { rejected, errorName, errorMessage, profile: window.__pilotProfile };
          }, kind === "unsupported")));
        });
        const { profile, ...outcome } = result;
        const fetch = profile.fetch.filter(({ url }) => url.endsWith(".wasm"));
        faults.push({ case: kind, ...outcome, fetch, sha256Count: profile.sha256.length });
      } finally {
        await context.close();
      }
    } finally {
      await server.close();
    }
  }
  return faults;
}

function assertIntegrityFaults(faults) {
  for (const { case: kind, rejected, errorName, errorMessage, fetch, sha256Count } of faults) {
    assert.ok(rejected, `${kind} Wasm unexpectedly loaded`);
    if (kind === "unsupported") {
      assert.match(errorMessage, /Secure SHA-256 unavailable/);
      assert.equal(fetch.length, 0, "Missing Web Crypto must prevent Wasm fetches");
      assert.equal(sha256Count, 0);
    } else {
      const jq = fetch.find(({ url }) => url.includes("/assets/m-jq-"));
      assert.ok(jq, `Missing m-jq fetch for ${kind}`);
      if (kind === "unsupportedFallback") {
        assert.equal(jq.hasIntegrity, false);
        assert.ok(sha256Count > 0, "Fallback did not use Web Crypto");
        assert.equal(errorMessage, "Asset SHA-256 mismatch");
      } else {
        assert.equal(jq.hasIntegrity, true);
        assert.equal(jq.status, undefined, `Native fetch exposed a response for ${kind}`);
        assert.equal(sha256Count, 0, `Native SRI used Web Crypto for ${kind}`);
        assert.equal(errorName, "TypeError");
        assert.match(errorMessage, /Failed to fetch/);
      }
    }
  }
}

async function profilePairs(browser, server, cohort, commands, count, seed, { instrument = false } = {}) {
  const warm = cohort === "warmHttpNewRealm";
  const results = {};
  const run = { skippedWorkers: 0, nonzeroSubprocesses: 0 };
  for (const command of commands) {
    const samples = { control: [], pilot: [] };
    const contexts = new Map();
    try {
      if (warm) {
        for (const arm of ARMS) {
          const context = await browser.newContext({ serviceWorkers: "block" });
          contexts.set(arm, context);
          await checkSmoke(context, server, arm, "smoke", run);
        }
      }
      for (const { index, first } of pairOrder(count, seed)) {
        for (const arm of [first, first === "control" ? "pilot" : "control"]) {
          const context = warm ? contexts.get(arm) : await browser.newContext({ serviceWorkers: "block" });
          try {
            const since = server.log.length;
            const result = await trip(context, `${server.url}/${arm}/index.html#${command}`, server, since, { instrument });
            assertResult(run, arm, command, result?.result);
            const requests = completedRequests(server, since, arm);
            if (warm) {
              assert.equal(requests.size, 0, `Unexpected HTTP cache miss for ${arm}/${command}`);
            } else {
              const kernels = [...requests].filter((path) => path.endsWith(".wasm"));
              const expected = arm === "control" ? "kernel.core" : "primary";
              assert.equal(kernels.length, 1, `${arm}/${command} cold Wasm graph`);
              assert.ok(kernels[0].includes(`/assets/${expected}-`), `Unexpected cold Wasm asset ${kernels[0]}`);
            }
            samples[arm].push(summarizeProfileSample(index, result));
          } finally {
            if (!warm) await context.close();
          }
        }
      }
    } finally {
      for (const context of contexts.values()) await context.close();
    }
    const summary = Object.fromEntries(Object.keys(samples.control[0]).filter((key) => key !== "index").map((key) => {
      const [control, pilot] = ARMS.map((arm) =>
        summarizeCohort(samples[arm].map((sample) => sample[key].totalMs ?? sample[key])));
      return [key, { control, pilot, deltaP50Ms: pilot.p50 - control.p50, deltaP95Ms: pilot.p95 - control.p95 }];
    }));
    results[command] = { samples, summary };
  }
  return results;
}

function printProfileSizes(assets, manifest) {
  console.log("Graph assets in bytes");
  console.table(ARMS.flatMap((arm) => assets[arm].map((asset) => ({ arm, ...asset }))));
  const rows = [{ section: "manifest", rawBytes: manifest.rawBytes, gzipBytes: manifest.gzipBytes,
    brotliBytes: manifest.brotliBytes }];
  const add = (name, sections) => {
    for (const [section, sizes] of Object.entries(sections)) rows.push({ section: `${name} ${section}`, ...sizes });
  };
  for (const [name, sections] of Object.entries(manifest.assets)) add(name, sections);
  const { groups, groupsCount, ...installer } = manifest.installer;
  installer.total = { ...installer.total, count: groupsCount };
  add("installer", installer);
  for (const { id, ...sections } of groups) add(`installer ${id}`, sections);
  console.log("Manifest JSON and standalone sections in bytes");
  console.table(rows, ["section", "count", "dependenciesCount", "dependsOnCount", "rawBytes", "gzipBytes", "brotliBytes"]);
}

function printProfileTimings(label, results) {
  console.log(`${label} (ms)`);
  console.table(Object.entries(results).flatMap(([command, { summary }]) =>
    Object.entries(summary).map(([phase, { control, pilot, deltaP50Ms, deltaP95Ms }]) => ({
      command, phase, pairs: control.n, controlP50: control.p50.toFixed(2), controlP95: control.p95.toFixed(2),
      pilotP50: pilot.p50.toFixed(2), pilotP95: pilot.p95.toFixed(2),
      deltaP50: deltaP50Ms.toFixed(2), deltaP95: deltaP95Ms.toFixed(2),
    }))));
}

async function profileRun(browser, files, servers, entries, seed, buildSha) {
  const assets = assetBreakdown(files);
  const manifest = manifestBreakdown(readFileSync(entries.pilot, "utf8"));
  printProfileSizes(assets, manifest);
  const graph = { sizes: {}, skippedWorkers: 0, nonzeroSubprocesses: 0 };
  for (const arm of ARMS) graph.sizes[arm] = await measureGraph(browser, servers.none, files, arm, graph);
  console.log("Eager and total graph bytes");
  console.table(ARMS.flatMap((arm) => Object.entries(graph.sizes[arm]).map(([encoding, sizes]) =>
    ({ arm, encoding, ...sizes }))));
  const graphDelta = Object.fromEntries(Object.entries(graph.sizes.pilot).map(([encoding, pilot]) => {
    const control = graph.sizes.control[encoding];
    return [encoding, { eagerBytes: pilot.eagerBytes - control.eagerBytes,
      totalBytes: pilot.totalBytes - control.totalBytes }];
  }));
  console.log("Graph delta in bytes (pilot minus control)");
  console.table(graphDelta);
  const warm = servers[PROFILE.warmHttpNewRealm];
  const baseline = await profilePairs(browser, warm, "warmHttpNewRealm", ["jq", "yq"], 10, seed);
  printProfileTimings("warmHttpNewRealm without instrumentation", baseline);
  const instrumented = await profilePairs(browser, warm, "warmHttpNewRealm", ["jq", "yq"], 15, seed, { instrument: true });
  const sri = Object.fromEntries(Object.entries(instrumented).map(([command, { samples }]) => {
    const calls = samples.pilot.flatMap((sample) => sample.fetch.calls.filter(({ url }) => url.endsWith(".wasm")));
    return [command, {
      fetchCount: calls.length, integrityFetchCount: calls.filter(({ hasIntegrity }) => hasIntegrity).length,
      sha256Count: samples.pilot.reduce((sum, sample) => sum + sample.sha256.count, 0),
    }];
  }));
  printProfileTimings("warmHttpNewRealm with instrumentation", instrumented);
  const overhead = Object.fromEntries(["jq", "yq"].map((command) => [command,
    Object.fromEntries(ARMS.map((arm) => {
      const before = baseline[command].summary.endToEndMs[arm];
      const after = instrumented[command].summary.endToEndMs[arm];
      return [arm, { deltaP50Ms: after.p50 - before.p50, deltaP95Ms: after.p95 - before.p95 }];
    }))]));
  console.log("Instrumentation overhead by command and arm (ms)");
  console.table(Object.entries(overhead).flatMap(([command, arms]) =>
    ARMS.map((arm) => ({ command, arm, ...arms[arm] }))));
  const cold4g = await profilePairs(browser, servers[PROFILE.cold4g], "cold4g", ["echo", "grep"], 10, seed);
  printProfileTimings("cold4g", cold4g);
  return {
    engine: browser.browserType().name(), browserVersion: browser.version(), buildSha, seed,
    assets, manifest, graphSizes: graph.sizes, graphDelta, warmHttpNewRealm: { baseline, instrumented, overhead }, cold4g,
    sri, integrityFaults: await profileIntegrityFaults(browser, files),
    notes: [
      "startMs and moduleEvalMs use the navigation time origin. Operation times can overlap.",
      "Fetch settlement with SRI includes downloading and verifying the decoded body.",
      "Stream pull timing includes waiting for source bytes and copying into the bounded stream.",
      "Reflection timings cover the native imports/exports calls. Sequential table reads include intervening installer work.",
      "Response URLs describe the compile input. An absent URL does not prove a V8 code cache miss.",
      "Manifest sizes describe standalone JSON. Compressed sizes are not additive within bundled JavaScript.",
    ],
  };
}

async function main() {
  assert.equal(process.env.GITHUB_ACTIONS, "true", "The Chromium pilot builds and runs in GitHub Actions");
  assert.equal(process.env.GITHUB_EVENT_NAME, "workflow_dispatch");
  const stage = resolveStageDir("tmp/lazy-pilot-ci");
  const path = join(stage, "evidence.json");
  const profiling = process.env.PILOT_PROFILE === "1";
  const seed = Number(process.env.PILOT_SEED);
  const evidence = newEvidence(process.env.GITHUB_SHA, seed);
  const servers = {};
  const workspaceSnapshot = releaseSnapshot(repoRoot, ["package-lock.json", ...defaultReleasePaths(repoRoot)]);
  const base = join(stage, "base");
  const current = join(stage, "current");
  let built;
  let profile;
  if (!profiling) persist(path, evidence);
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
    if (profiling) {
      const browser = await chromium.launch({ headless: true });
      try {
        assert.equal(browser.browserType().name(), evidence.engine);
        profile = await profileRun(browser, files, servers, built.entries, seed, evidence.buildSha);
        assertIntegrityFaults(profile.integrityFaults);
        for (const [command, { fetchCount, integrityFetchCount, sha256Count }] of Object.entries(profile.sri)) {
          assert.ok(fetchCount > 0, `Missing instrumented ${command} Wasm fetches`);
          assert.equal(integrityFetchCount, fetchCount, `Missing SRI for ${command} Wasm`);
          assert.equal(sha256Count, 0, `Unexpected Web Crypto digest for ${command} Wasm`);
        }
      } finally {
        await browser.close();
      }
      return;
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
      if (profile) persist(join(stage, "profile.json"), profile);
    } finally {
      if (!profiling) persist(path, evidence);
    }
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main().catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
}
