import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { Bash } from "../host/index.js";
import { Bash as Browser } from "../host/browser.js";
import { bashState, createFacade } from "../host/core/facade.js";
import { nodeLoader } from "../host/node/load.js";
import { validate } from "../host/core/net-policy.js";

const url = "https://example.invalid/v1";
const req = {
  url, method: "PATCH", timeoutMs: 100, followRedirects: true, maxRedirects: 3,
  headers: [{ name: "x-demo", value: Uint8Array.of(65) }], body: Uint8Array.of(0, 255),
};

test("no default grant and no browser fallback to ambient fetch", async t => {
  await Browser.precompile(readFileSync(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url)));
  const ambient = t.mock.method(globalThis, "fetch", () => assert.fail("ambient fetch"));
  for (const b of [new Bash(), new Browser({ network: { allowedUrlPrefixes: [url] } })]) {
    const state = bashState(b);
    assert.equal(state.fetchHandler, undefined);
    assert.equal(state.config().grants.network, false);
    assert.ok(!b.getCommandNames().includes("curl"));
    assert.equal((await b.exec("curl --help")).exitCode, 127);
    assert.equal(await b.fs.exists("/usr/bin/curl"), false);
  }
  assert.equal(ambient.mock.callCount(), 0);
});

test("explicit fetch receives binary uploads and takes precedence over the policy transport", async () => {
  let validations = 0;
  const { Bash: Shell } = createFacade(nodeLoader, {}, config => {
    validate(config);
    validations++;
    return () => assert.fail("unexpected policy request");
  });
  assert.throws(() => new Shell({ network: { allowedUrlPrefixes: ["no scheme"] } }), TypeError);
  const calls = [];
  const controller = new AbortController();
  const b = new Shell({
    network: {},
    fetch: async (...args) => {
      calls.push(args);
      return { status: 200, statusText: "OK", headers: { kind: "demo" }, url, body: "é" };
    },
  });
  assert.equal(validations, 1);
  assert.throws(() => b.execSync(":"), { name: "AsyncCapabilityError" });
  const state = bashState(b);
  assert.equal(state.config().grants.network, true);
  const response = await state.fetchHandler(req, controller.signal);
  assert.deepEqual(calls, [[url, {
    method: "PATCH", timeoutMs: 100, followRedirects: true, maxRedirects: 3,
    headers: { "x-demo": "A" }, body: req.body, signal: controller.signal,
  }]]);
  assert.deepEqual(response.body, Uint8Array.of(195, 169));
  assert.deepEqual(response.headers, [{ name: "kind", value: new TextEncoder().encode("demo") }]);
  assert.deepEqual(response.redirectChain, []);
});

test("curl forwards the first positive timeout to explicit fetch", async () => {
  const { Bash: Shell } = await import("@sentropic/bash");
  const seen = [];
  const shell = new Shell({ fetch: async (target, { timeoutMs }) => {
    seen.push(timeoutMs);
    return { url: target, status: 200, statusText: "OK", headers: {}, body: "ok\n" };
  } });
  for (const [flags, ms] of [
    ["--max-time 0", 30000],
    ["-m 0", 30000],
    ["--connect-timeout 0", 30000],
    ["--max-time 0 --connect-timeout 0", 30000],
    ["--max-time 0 --connect-timeout 0.01", 10],
    ["--max-time 5 --connect-timeout 0.01", 5000],
    ["--max-time 0 --connect-timeout 5", 5000],
  ]) {
    const result = await shell.exec(`curl ${flags} ${url}`);
    assert.equal(result.exitCode, 0, result.stderr);
    assert.deepEqual(seen.splice(0), [ms], flags);
  }
});

test("a zero wire timeout uses the default on both host paths", async () => {
  let forwarded;
  const explicit = new Bash({ fetch: async (target, options) => {
    forwarded = options.timeoutMs;
    return { url: target, status: 200, statusText: "OK", headers: {}, body: "" };
  } });
  const zero = { ...req, method: "GET", timeoutMs: 0 };
  await bashState(explicit).fetchHandler(zero);
  assert.equal(forwarded, 30000);
  const policy = new Bash({ network: {} });
  await assert.rejects(bashState(policy).fetchHandler(zero), { code: "access-denied" });
});

test("browser fetch is explicit and shell-local", async () => {
  const body = Uint8Array.of(0, 255);
  const b = new Browser({ fetch: async () => ({ status: 200, statusText: "OK", url, headers: {}, body }) });
  const state = bashState(b);
  assert.equal(state.config().grants.network, true);
  assert.deepEqual((await state.fetchHandler(req)).body, body);
  assert.equal(bashState(new Browser()).config().grants.network, false);
});

test("inherited transport options cannot grant network access", () => {
  const { Bash: Shell } = createFacade(nodeLoader, {}, () => assert.fail("inherited policy"));
  const b = new Shell(Object.create({ fetch() {}, network: {} }));
  assert.equal(bashState(b).config().grants.network, false);
  assert.equal(b.execSync("echo ok").stdout, "ok\n");
});

test("package filters curl discovery, both stubs and execution together", async () => {
  const { Bash: Shell, getCommandNames, getNetworkCommandNames } = await import("@sentropic/bash");
  assert.ok(!getCommandNames().includes("curl"));
  assert.deepEqual(getNetworkCommandNames(), ["curl"]);
  const calls = [];
  const fetch = async (target, options) => {
    calls.push([target, options]);
    return { status: 200, statusText: "OK", headers: {}, url: target, body: "done" };
  };
  for (const options of [{ commands: ["curl"] }, { commands: [], fetch }]) {
    const shell = new Shell(options);
    assert.deepEqual(shell.getCommandNames(), []);
    assert.equal((await shell.exec("command -v curl")).exitCode, 1);
    assert.equal((await shell.exec("curl " + url)).exitCode, 127);
    for (const dir of ["/bin", "/usr/bin"]) assert.equal(await shell.fs.exists(dir + "/curl"), false);
  }
  assert.equal(calls.length, 0);
  const shell = new Shell({ commands: ["curl"], fetch, network: {}, files: { "/data": req.body } });
  assert.deepEqual(shell.getCommandNames(), ["curl"]);
  for (const dir of ["/bin", "/usr/bin"]) assert.equal(await shell.fs.exists(dir + "/curl"), true);
  const result = await shell.exec("curl -X PATCH --data-binary @data -H 'X-Demo: A' --max-redirs 3 " + url);
  assert.equal(result.exitCode, 0, result.stderr);
  assert.equal(result.stdout, "done");
  assert.equal(calls.length, 1);
  const [[target, options]] = calls;
  assert.equal(target, url);
  assert.equal(options.method, "PATCH");
  assert.deepEqual(options.body, req.body);
  assert.equal(options.headers["X-Demo"], "A");
  assert.equal(options.maxRedirects, 3);
  assert.ok(options.signal instanceof AbortSignal);
});

test("packaged Node policy validates synchronously and denies unlisted URLs", async () => {
  const { Bash: Shell } = await import("@sentropic/bash");
  assert.throws(() => new Shell({ network: { allowedUrlPrefixes: ["no scheme"] } }), TypeError);
  const shell = new Shell({ network: {} });
  assert.throws(() => shell.execSync(":"), { name: "AsyncCapabilityError" });
  assert.equal((await shell.exec("curl " + url)).exitCode, 7);
});

test("browser package runs only an explicit fetch and discards cancelled output", async t => {
  const { Bash: Shell } = await import("@sentropic/bash/browser");
  await Shell.precompile(readFileSync(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url)));
  const ambient = t.mock.method(globalThis, "fetch", () => assert.fail("ambient fetch"));
  const denied = new Shell({ network: { allowedUrlPrefixes: [url] } });
  assert.equal((await denied.exec("curl " + url)).exitCode, 127);
  const controller = new AbortController();
  let firstSignal;
  const shell = new Shell({ fetch: async (target, { signal }) => {
    const body = firstSignal ? "fresh" : "stale";
    if (!firstSignal) {
      firstSignal = signal;
      controller.abort();
    }
    return { url: target, status: 200, statusText: "OK", headers: {}, body };
  } });
  const result = await shell.exec("curl -o kept " + url, { signal: controller.signal });
  assert.equal(result.exitCode, 124);
  assert.equal(firstSignal.aborted, true);
  assert.equal(await shell.fs.exists("/home/user/kept"), false);
  assert.equal((await shell.exec("curl " + url)).stdout, "fresh");
  assert.equal(ambient.mock.callCount(), 0);
});
