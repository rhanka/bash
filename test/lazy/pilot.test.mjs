import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { get } from "node:http";
import { join } from "node:path";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { runPilotGate } from "../../tools/lazy/pilot.mjs";
import { createPilotServer } from "../../tools/lazy/server.mjs";
import { evaluatePilotGate, nearestRank, pairOrder, summarizeCohort } from "../../tools/lazy/timing.mjs";
import viteConfig from "../../tools/lazy/vite/vite.config.mjs";

const budgets = {
  installedRepeat: { jq: 3, yq: 3 },
  compiledFreshStore: { jq: 5, yq: 5 },
  warmHttpNewRealm: { jq: 20, yq: 25 },
  cold4g: { jq: 250, yq: 330 },
};

function evidence() {
  const cohorts = {};
  for (const [name, commands] of Object.entries(budgets)) {
    cohorts[name] = {};
    for (const [command, budget] of Object.entries(commands)) {
      cohorts[name][command] = { control: Array(30).fill(40), pilot: Array(30).fill(40 + budget) };
    }
  }
  const run = {
    skippedWorkers: 0, validControl: true, oracleMatches: true, timeouts: 0, nonzeroSubprocesses: 0,
    cohorts,
    sizes: {
      control: {
        gzip: { eagerBytes: 200_000, totalBytes: 300_000 },
        brotli: { eagerBytes: 150_000, totalBytes: 250_000 },
      },
      pilot: {
        gzip: { eagerBytes: 100_000, totalBytes: 320_000 },
        brotli: { eagerBytes: 75_000, totalBytes: 268_000 },
      },
    },
  };
  return {
    browserVersion: "123.0.0.0", buildSha: "1677d088c5", engine: "chromium", seed: 0,
    instrumentationAbsent: true, defaultReleaseUnchanged: true,
    runs: Array.from({ length: 3 }, () => structuredClone(run)),
  };
}

test("seeded pairs start reproducibly and alternate", () => {
  const order = pairOrder(6, 0);
  assert.deepEqual(order, pairOrder(6, 0));
  assert.notEqual(order[0].first, pairOrder(6, 1)[0].first);
  assert.deepEqual(order.map(({ index }) => index), [0, 1, 2, 3, 4, 5]);
  assert.ok(order.every(({ first }, index) => ["control", "pilot"].includes(first) &&
    (index === 0 || first !== order[index - 1].first)));
  assert.deepEqual(pairOrder(0, 0), []);
});

test("nearest rank picks the 29th of 30 ascending values for p95", () => {
  const samples = Array.from({ length: 30 }, (_, index) => 30 - index);
  assert.equal(nearestRank(samples, 0.95), 29);
  assert.deepEqual(summarizeCohort(samples), { n: 30, p50: 15, p95: 29, min: 1, max: 30 });
  assert.equal(samples[0], 30);
  assert.equal(nearestRank([0], 1), 0);
  for (const p of [0, -1, 1.1, NaN]) assert.throws(() => nearestRank([1], p), RangeError);
  for (const invalid of [[], [-1], [NaN], [Infinity], ["1"], Array(1)]) {
    assert.throws(() => summarizeCohort(invalid), TypeError);
  }
});

test("gate accepts three runs at the exact timing and size limits", () => {
  const result = evaluatePilotGate(evidence());
  assert.equal(result.pass, true);
  assert.deepEqual(result.failures, []);
  assert.equal(result.summary.runs.length, 3);
  assert.equal(result.summary.runs[0].cohorts.cold4g.yq.incrementalP95Ms, 330);
  assert.deepEqual(result.summary.runs[0].value.brotli, { eagerSavings: 75_000, graphGrowth: 18_000 });
});

test("gate fails on each independent evidence violation", async (t) => {
  const cases = [
    ["missing browser version", (data) => delete data.browserVersion, /browserVersion/],
    ["missing build SHA", (data) => delete data.buildSha, /buildSha/],
    ["missing seed", (data) => delete data.seed, /seed/],
    ["missing runs", (data) => delete data.runs, /exactly 3/],
    ["two runs", (data) => data.runs.pop(), /exactly 3/],
    ["four runs", (data, run) => data.runs.push(run), /exactly 3/],
    ["unsupported engine", (data) => { data.engine = "unknown"; }, /Chromium/],
    ["skipped worker", (_, run) => { run.skippedWorkers = 1; }, /skippedWorkers/],
    ["invalid control", (_, run) => { run.validControl = false; }, /validControl/],
    ["oracle mismatch", (_, run) => { run.oracleMatches = false; }, /oracleMatches/],
    ["timeout", (_, run) => { run.timeouts = 1; }, /timeouts/],
    ["nonzero subprocess", (_, run) => { run.nonzeroSubprocesses = 1; }, /nonzeroSubprocesses/],
    ["instrumentation present", (data) => { data.instrumentationAbsent = false; }, /instrumentationAbsent/],
    ["default release changed", (data) => { data.defaultReleaseUnchanged = false; }, /defaultReleaseUnchanged/],
    ["29 control samples", (_, run) => run.cohorts.installedRepeat.jq.control.pop(), /control must have 30/],
    ["29 pilot samples", (_, run) => run.cohorts.installedRepeat.jq.pilot.pop(), /pilot must have 30/],
    ["invalid sample", (_, run) => { run.cohorts.installedRepeat.jq.pilot[0] = -1; }, /nonnegative samples/],
  ];
  for (const [name, commands] of Object.entries(budgets)) {
    for (const command of Object.keys(commands)) {
      cases.push([`${name} ${command} p95`, (_, run) => {
        const samples = run.cohorts[name][command].pilot;
        samples[28]++;
        samples[29]++;
      }, new RegExp(`${name} ${command} incremental p95`)]);
    }
  }
  for (const encoding of ["gzip", "brotli"]) {
    cases.push(
      [`${encoding} eager savings`, (_, run) => { run.sizes.pilot[encoding].eagerBytes++; },
        new RegExp(`${encoding} eager savings`)],
      [`${encoding} graph growth`, (_, run) => { run.sizes.pilot[encoding].totalBytes++; },
        new RegExp(`${encoding} graph growth`)],
    );
  }
  for (const [name, mutate, message] of cases) {
    await t.test(name, () => {
      const data = evidence();
      mutate(data, data.runs[1]);
      const result = evaluatePilotGate(data);
      assert.equal(result.pass, false);
      assert.equal(result.failures.length, 1);
      assert.match(result.failures[0], message);
      if (result.failures[0].startsWith("Run 2 ")) {
        assert.deepEqual(result.summary.runs.map(({ pass }) => pass), [true, false, true]);
      }
    });
  }
});

const wasm = Buffer.from([0, 97, 115, 109, 1, 0, 0, 0]);

function request(url, options) {
  return new Promise((resolve, reject) => get(url, options, resolve).once("error", reject));
}

function readBody(response) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    response.on("data", (chunk) => chunks.push(chunk));
    response.once("end", () => resolve({ body: Buffer.concat(chunks), aborted: false }));
    response.once("aborted", () => resolve({ body: Buffer.concat(chunks), aborted: true }));
    response.once("error", reject);
  });
}

async function waitFor(predicate) {
  const deadline = performance.now() + 5000;
  while (!predicate()) {
    assert.ok(performance.now() < deadline, "Timed out waiting for the server log");
    await delay(5);
  }
}

test("server exposes only declared routes and records real HTTP metadata and fault bodies", async (t) => {
  const server = await createPilotServer({ files: new Map([
    ["/ok", { body: wasm, cacheControl: "public, max-age=60" }],
    ["/fallback", { body: wasm, contentType: "application/octet-stream" }],
    ["/missing", { body: wasm, fault: 404 }],
    ["/failure", { body: wasm, fault: 500 }],
    ["/short", { body: wasm, fault: "truncated" }],
    ["/long", { body: wasm, fault: "oversized" }],
    ["/bad", { body: wasm, fault: "corrupt" }],
  ]) });
  t.after(() => server.close());
  assert.equal(new URL(server.url).hostname, "127.0.0.1");
  const cases = [
    ["/ok", 200, wasm, null],
    ["/fallback", 200, wasm, null],
    ["/missing", 404, Buffer.from("Not found\n"), 404],
    ["/undeclared", 404, Buffer.from("Not found\n"), 404],
    ["/failure", 500, Buffer.from("Server error\n"), 500],
    ["/short", 200, wasm.subarray(0, -1), "truncated"],
    ["/long", 200, Buffer.concat([wasm, Buffer.of(0)]), "oversized"],
    ["/bad", 200, Buffer.of(1, ...wasm.subarray(1)), "corrupt"],
  ];
  for (const [path, status, expected, fault] of cases) {
    const response = await request(server.url + path);
    const { body, aborted } = await readBody(response);
    const contentType = status !== 200 ? "text/plain; charset=utf-8" :
      path === "/fallback" ? "application/octet-stream" : "application/wasm";
    assert.equal(response.statusCode, status, path);
    assert.equal(response.headers["content-type"], contentType, path);
    assert.equal(response.headers["cache-control"], path === "/ok" ? "public, max-age=60" : "no-store", path);
    assert.equal(response.headers.vary, "Accept-Encoding", path);
    assert.equal(aborted, path === "/short", path);
    assert.deepEqual(body, expected, path);
    const entry = server.log.at(-1);
    assert.deepEqual(entry, { path, status, bytesSent: expected.length, contentType,
      startedAt: entry.startedAt, finishedAt: entry.finishedAt, fault });
    assert.ok(Number.isFinite(entry.startedAt) && entry.finishedAt >= entry.startedAt);
  }
  server.resetLog();
  assert.deepEqual(server.log, []);
  const response = await request(server.url + "/ok?cache=bust");
  await readBody(response);
  assert.equal(server.log[0].path, "/ok");
});

test("headers and body barriers release independently and in order", async (t) => {
  const server = await createPilotServer({ files: { "/held": { body: wasm, holdHeaders: true, holdBody: true } } });
  t.after(() => server.close());
  const pending = request(server.url + "/held");
  await waitFor(() => server.log.length === 1);
  assert.equal(server.log[0].status, 0);
  server.releaseHeaders("/held");
  const response = await pending;
  const body = readBody(response);
  assert.equal(response.statusCode, 200);
  assert.equal(server.log[0].bytesSent, 0);
  assert.equal(server.log[0].finishedAt, null);
  server.releaseBody("/held");
  assert.deepEqual(await body, { body: wasm, aborted: false });
});

test("client abort cancels a stall and close destroys blocked sockets", async (t) => {
  const server = await createPilotServer({ files: {
    "/stall": { body: wasm, fault: "stall", stallMs: 60_000 },
    "/held": { body: wasm, holdHeaders: true },
  } });
  t.after(() => server.close());
  const controller = new AbortController();
  const stalled = assert.rejects(request(server.url + "/stall", { signal: controller.signal }), { name: "AbortError" });
  await waitFor(() => server.log.length === 1);
  assert.equal(server.log[0].status, 0);
  controller.abort();
  await stalled;
  await waitFor(() => server.log[0].finishedAt !== null);
  assert.equal(server.log[0].bytesSent, 0);
  assert.equal(server.log[0].fault, "stall");

  const held = assert.rejects(request(server.url + "/held"), { code: "ECONNRESET" });
  await waitFor(() => server.log.length === 2);
  await server.close();
  await held;
  await server.close();
});

for (const [profile, rtt] of [["legacy-20ms", 20], ["4g-80ms", 80]]) {
  test(`server applies the ${profile} RTT and transfer rate`, async (t) => {
    const body = Buffer.alloc(25_000);
    const server = await createPilotServer({ files: { "/asset": { body } }, profile });
    t.after(() => server.close());
    const start = performance.now();
    const received = await readBody(await request(server.url + "/asset"));
    assert.ok(performance.now() - start >= rtt + 40 - 2);
    assert.deepEqual(received, { body, aborted: false });
  });
}

test("pilot command accepts passing evidence and exits 1 for failed or missing evidence", (t) => {
  mkdirSync(new URL("../../tmp/", import.meta.url), { recursive: true });
  const dir = mkdtempSync(fileURLToPath(new URL("../../tmp/.pilot-test-", import.meta.url)));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const file = join(dir, "evidence.json");
  const args = ["--profile", "jq-yq", "--gate"];
  const script = fileURLToPath(new URL("../../tools/lazy/pilot.mjs", import.meta.url));
  const invoke = (...options) => spawnSync(process.execPath, [script, ...args, ...options],
    { encoding: "utf8", timeout: 5000 });

  const data = evidence();
  writeFileSync(file, JSON.stringify(data));
  assert.equal(runPilotGate([...args, "--evidence", file]).pass, true);
  const accepted = invoke("--evidence", file);
  assert.equal(accepted.status, 0, accepted.stderr);
  assert.match(accepted.stdout, /3\/3 recorded runs passed/);
  data.runs[1].oracleMatches = false;
  writeFileSync(file, JSON.stringify(data));
  const failed = invoke("--evidence", file);
  assert.equal(failed.status, 1);
  assert.match(failed.stderr, /Run 2.*oracleMatches/);
  assert.equal(invoke("--evidence", join(dir, "missing.json")).status, 1);
  const missingOption = invoke();
  assert.match(missingOption.stderr, /--evidence/);
  assert.equal(missingOption.status, 1);
  writeFileSync(file, "{");
  assert.equal(invoke("--evidence", file).status, 1);
});

test("Vite templates use the real browser entry for the page and worker", () => {
  const read = (name) => readFileSync(new URL(`../../tools/lazy/vite/${name}`, import.meta.url), "utf8");
  assert.deepEqual(viteConfig.optimizeDeps.exclude, ["@sentropic/bash"]);
  assert.equal(viteConfig.build.assetsInlineLimit, 0);
  assert.equal(typeof viteConfig.base, "string");
  if (process.env.PILOT_VITE_BASE === undefined) assert.equal(viteConfig.base, "/lazy-pilot/");
  else assert.equal(viteConfig.base, process.env.PILOT_VITE_BASE);
  assert.match(read("index.html"), /<script type="module" src="\.\/main\.js">/);
  const main = read("main.js");
  const worker = read("worker.js");
  for (const source of [main, worker]) {
    assert.match(source, /import \{ Bash \} from "@sentropic\/bash\/browser"/);
    assert.match(source, /await bash\.exec\(command\)/);
    assert.match(source, /echo hi/);
    assert.match(source, /jq -n '1\+1'/);
    assert.doesNotMatch(source, /node:|\b(?:mock|fake|WebAssembly|compile)\b/i);
  }
  assert.match(main, /new Worker\(new URL\("\.\/worker\.js", import\.meta\.url\), \{ type: "module" \}\)/);
  assert.match(main, /grep -c x/);
  assert.match(main, /yq '\.a'/);
  assert.match(main, /window\.__pilotResult/);
  assert.match(worker, /self\.postMessage/);
});
