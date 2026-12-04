import assert from "node:assert/strict";
import { test } from "node:test";
import { AsyncCapabilityError, Bash, InMemoryFs } from "../host/index.js";
import { forAgent } from "../host/agent.js";
import { agentApi } from "../host/core/agent-api.js";

test("the factory fixes pilot options and seals custom registration", async () => {
  const options = { files: {}, read: async () => null };
  const invalid = { name: "TypeError", message: "invalid agent option" };
  for (const override of [{ cwd: "/" }, { env: {} }, { sleep() {} }, { [Symbol()]: true }]) {
    assert.throws(() => forAgent({ ...options, ...override }), invalid);
  }
  const bash = forAgent(options);
  assert.throws(() => bash.registerCommand({ name: "mcp_read", execute() {} }), invalid);
  for (const override of [{ env: {} }, { cwd: "/" }, { rawScript: false }, { stdinKind: "bytes" },
    { args: [] }, { stdin: new Uint8Array() }, { bypass: "mcp_read" }, { signal: {} },
    { signal: Object.create(AbortSignal.prototype) }]) {
    await assert.rejects(bash.exec("pwd", override), invalid);
  }
  assert.deepEqual(bash.getCommandNames(), ["cat", "grep", "ls", "printf", "pwd"]);
  assert.equal((await bash.exec("  pwd", { rawScript: true, stdinKind: "text" })).stdout, "/input\n");
});

test("pilot admission refuses utility switches outside the slice and preserves printf data", async () => {
  let calls = 0;
  const bash = forAgent({ files: {}, read: async () => { calls++; return "read"; } });
  const read = `mcp_read '{"key":"topic"}'`;
  for (const script of ["pwd x", "ls -a", "cat -- x", "grep -n -v x", "printf -v value '%s' x", "printf '%d' 1"]) {
    const result = await bash.exec(`${read}; ${script}`);
    assert.deepEqual([result.stdout, result.stderr, result.exitCode], ["", "bash: agent script refused\n", 126]);
    assert.equal(result.metrics.status, "refused");
  }
  assert.equal(calls, 0);
  assert.equal((await bash.exec("printf '%s' '-v'")).stdout, "-v");
});

test("the public pilot sends only a decoded key and a bounded revocable port", async () => {
  const calls = [];
  const bash = forAgent({ files: {}, read: async (args, options) => {
    calls.push([args, options]);
    if (args.key === "missing") return null;
    if (args.key === "failed") throw new Error("private");
    if (args.key === "large") return "é".repeat(129);
    if (args.key === "edge") return "é".repeat(114) + '"';
    if (args.key === "next") return "é".repeat(114) + '"!';
    return "café";
  } });
  const exec = async (script, expected) => {
    const result = await bash.exec(script, { rawScript: true });
    const { stdout, stderr, exitCode } = result;
    assert.deepEqual([stdout, stderr, exitCode], expected);
    checkMetrics(result, exitCode === 2 ? "refused" : "completed");
  };
  for (const argv of ["", "'{'", "'{}'", "'{\"key\":\"UP\"}'", "'{\"key\":\"x\",\"extra\":1}'",
    "'{\"key\":\"topic\"}' extra", `'${"é".repeat(129)}'`]) {
    await exec("mcp_read " + argv, ["", "mcp_read: invalid arguments\n", 2]);
  }
  await exec(`mcp_read '${JSON.stringify({ key: "topic\n" })}'`, ["", "mcp_read: invalid arguments\n", 2]);
  assert.equal(calls.length, 0);
  await exec(`mcp_read '{"key":"topic"}'`, ['{"key":"topic","value":"café"}\n', "", 0]);
  assert.deepEqual(calls[0][0], { key: "topic" });
  assert.deepEqual(Object.keys(calls[0][1]).sort(), ["maxBytes", "signal"]);
  assert.equal(calls[0][1].maxBytes, 256);
  assert.ok(calls[0][1].signal instanceof AbortSignal);
  for (const [key, message] of [["missing", "not found"], ["failed", "read failed"], ["large", "response too large"], ["next", "response too large"]]) {
    await exec(`mcp_read '{"key":"${key}"}'`, ["", `mcp_read: ${message}\n`, 1]);
  }
  const line = JSON.stringify({ key: "edge", value: "é".repeat(114) + '"' }) + "\n";
  assert.equal(Buffer.byteLength(line), 256);
  await exec(`mcp_read '{"key":"edge"}'`, [line, "", 0]);
  const padded = '{"key":"edge"}'.padEnd(256);
  await exec(`mcp_read '${padded}'`, [line, "", 0]);
  const before = calls.length;
  await exec(`mcp_read '${padded} '`, ["", "mcp_read: invalid arguments\n", 2]);
  assert.equal(calls.length, before);
});

async function agentShell(options = {}, loader) {
  const facade = loader ? (await import("../host/core/facade.js")).createFacade(loader) : { Bash, InMemoryFs };
  const bash = (loader ? agentApi(facade.Bash, facade.InMemoryFs).forAgent : forAgent)({ files: {}, read: async () => null, ...options });
  return { bash, exec: bash.exec.bind(bash) };
}

function checkMetrics(result, status, limitReason = null) {
  const { metrics } = result;
  assert.ok(metrics, "missing agent metrics");
  const stdoutBytes = result.stdoutKind === "bytes" ? result.stdout.length : Buffer.byteLength(result.stdout);
  const stderrBytes = Buffer.byteLength(result.stderr);
  assert.deepEqual({ ...metrics, durationMs: 0 }, {
    durationMs: 0, stdoutBytes, stderrBytes, outputBytes: stdoutBytes + stderrBytes,
    status, limitReason, truncated: limitReason === "maxOutputSize",
  });
  assert.ok(Number.isFinite(metrics.durationMs) && metrics.durationMs >= 0);
  assert.equal(Object.isFrozen(metrics), true);
  assert.equal(Object.getOwnPropertyDescriptor(result, "metrics").writable, false);
  assert.equal(Object.keys(result).includes("metrics"), false);
}

test("agent exec measures delivered bytes and preserves terminal status", async () => {
  let awaitedMs;
  const { exec } = await agentShell({
    files: { "/input/bytes": Uint8Array.of(0xef, 0xbb, 0xbf, 0xff, 10) },
    read: async () => {
      const start = performance.now();
      await new Promise((resolve) => setTimeout(resolve, 15));
      awaitedMs = performance.now() - start;
      return "café";
    },
  });
  const text = await exec("printf '%s' café");
  assert.equal(text.stdout, "café");
  assert.equal(text.metrics.stdoutBytes, 5);
  checkMetrics(text, "completed");
  assert.equal(Object.hasOwn(text, "stdoutKind"), false);
  const noMatch = await exec("grep -n never", { stdin: "content" });
  assert.equal(noMatch.exitCode, 1);
  checkMetrics(noMatch, "completed");
  const numbered = await exec("grep -n MATCH", { stdin: "quiet\nMATCH café\nseparator\nMATCH final" });
  assert.equal(numbered.stdout, "2:MATCH café\n4:MATCH final\n");
  assert.equal(numbered.metrics.stdoutBytes, 28);
  checkMetrics(numbered, "completed");
  checkMetrics(await exec("cat absent"), "completed");
  checkMetrics(await exec("echo refused"), "refused");
  const bytes = await exec("cat bytes");
  assert.equal(bytes.stdout, "ÿ\n");
  checkMetrics(bytes, "completed");
  const read = await exec(`mcp_read '{"key":"topic"}'`);
  checkMetrics(read, "completed");
  assert.ok(read.metrics.durationMs >= awaitedMs);
  assert.equal(Object.hasOwn(await new Bash().exec("printf ok"), "metrics"), false);
  assert.equal(Object.hasOwn(new Bash().execSync("printf ok"), "metrics"), false);
});
test("agent exec measures cumulative and early resource limits", async () => {
  const { exec } = await agentShell({ executionLimits: { maxOutputSize: 8, maxSourceBytes: 40 } });
  const output = await exec("printf 'hello'; printf 'world'");
  assert.deepEqual([output.stdout, output.stderr, output.exitCode], [
    "hello", "bash: pipeline: total output size exceeded (>8 bytes), increase executionLimits.maxOutputSize\n", 126,
  ]);
  checkMetrics(output, "limit-exceeded", "maxOutputSize");
  const early = await exec("é".repeat(21));
  assert.deepEqual([early.stdout, early.stderr, early.exitCode], [
    "", "bash: script input size limit exceeded (40 bytes)\n", 126,
  ]);
  checkMetrics(early, "limit-exceeded", "maxSourceBytes");
});

test("agent exec checks source and stdin bounds before encoding", async (t) => {
  const source = "é".repeat(21);
  const stdin = "α".repeat(6);
  const work = "λ".repeat(257);
  const encode = TextEncoder.prototype.encode;
  const encoded = [];
  t.mock.method(TextEncoder.prototype, "encode", function (text) {
    if (text === source || text === stdin || text === work) encoded.push(text);
    return encode.call(this, text);
  });
  const limited = await agentShell({ executionLimits: { maxSourceBytes: 40, maxInputBytes: 11 } });
  checkMetrics(await limited.exec(source), "limit-exceeded", "maxSourceBytes");
  const oversized = await limited.exec("cat", { stdin });
  assert.equal(oversized.stderr, "bash: stdin size limit exceeded (11 bytes)\n");
  checkMetrics(oversized, "limit-exceeded", "maxInputBytes");
  const oneUnit = await agentShell({ executionLimits: { maxWorkUnits: 1 } });
  checkMetrics(await oneUnit.exec("", { stdin: work }), "limit-exceeded", "maxWorkUnits");
  assert.deepEqual(encoded.map((text) => text.length), []);
  assert.equal((await limited.exec("cat", { stdin: "caté😀" })).stdout, "caté😀");
  const boundary = await agentShell({ executionLimits: { maxInputBytes: 262 } });
  assert.equal((await boundary.exec("cat", { stdin: "a".repeat(255) + "\ud800😀" })).stdout,
    "a".repeat(255) + "�😀");
});

test("agent source and stdin scans spend the fiber's aggregate work budget", async () => {
  const ordinary = (maxWorkUnits) => new Bash({ executionLimits: { maxWorkUnits } })
    .execSync("pwd", { rawScript: true });
  const limited = ordinary(3);
  assert.equal(limited.exitCode, 126);
  assert.match(limited.stderr, /aggregate work limit exceeded \(3\)/);
  assert.equal(ordinary(4).exitCode, 0);

  // Both boundaries include 4 execution units, 1 source scan, 1 preflight copy,
  // 36 analysis units and 1 admission unit. The 257-byte stdin adds 2 scan units.
  for (const [stdin, required] of [["", 43], ["x".repeat(257), 45]]) {
    const run = async (maxWorkUnits) => (await agentShell({ executionLimits: { maxWorkUnits } }))
      .exec("pwd", { stdin });
    const capped = await run(required - 1);
    assert.equal(capped.exitCode, 126);
    checkMetrics(capped, "limit-exceeded", "maxWorkUnits");
    const completed = await run(required);
    assert.equal(completed.exitCode, 0);
    assert.equal(completed.stdout, "/input\n");
    checkMetrics(completed, "completed");
  }
});

test("pilot analysis and execution work ceilings retain their own outcomes", async () => {
  // Nested substitutions force repeated scans of a long body within the source cap.
  const script = "printf " + "$(printf ".repeat(40) + "x;".repeat(7_500) + ")".repeat(40);
  const transfer = Math.ceil(script.length / 256) + Math.ceil(script.length / 32);
  const run = async (maxWorkUnits) => (await agentShell({ executionLimits: { maxWorkUnits } })).exec(script);
  for (const maxWorkUnits of [1_000, transfer + 100_000]) {
    const limited = await run(maxWorkUnits);
    assert.deepEqual([limited.stdout, limited.stderr, limited.exitCode], [
      "", `bash: execution: aggregate work limit exceeded (${maxWorkUnits})\n`, 126,
    ]);
    checkMetrics(limited, "limit-exceeded", "maxWorkUnits");
  }
  const refused = await run(transfer + 100_001);
  assert.deepEqual([refused.stdout, refused.stderr, refused.exitCode], ["", "bash: agent script refused\n", 126]);
  checkMetrics(refused, "refused");
});

const waitScript = `mcp_read '{"key":"wait"}'`;

function checkCancelled(result, status) {
  assert.deepEqual([result.stdout, result.stderr, result.exitCode], ["", "bash: execution aborted\n", 124]);
  assert.equal(Object.hasOwn(result.env, "?"), false);
  checkMetrics(result, status, status);
}

test("agent deadlines use the lower limit and revoke an entered read", async (t) => {
  for (const [ceiling, timeoutMs] of [[5_000, 50], [50, 5_000]]) {
    let calls = 0;
    let aborts = 0;
    const { exec } = await agentShell({
      executionLimits: { maxExecutionTimeMs: ceiling, maxExtensionCleanupTimeMs: 25 },
      read: (_, { signal }) => new Promise((resolve) => {
        calls++;
        const fallback = setTimeout(() => resolve("uninterrupted"), 600);
        signal.addEventListener("abort", () => {
          aborts++;
          clearTimeout(fallback);
          resolve("late");
        }, { once: true });
      }),
    });
    assert.equal((await exec("pwd")).stdout, "/input\n");
    const result = await exec(waitScript, { timeoutMs });
    t.diagnostic(`ceiling=${ceiling} request=${timeoutMs} elapsed=${result.metrics.durationMs.toFixed(1)} ms`);
    assert.equal(calls, 1);
    checkCancelled(result, "deadline");
    assert.equal(aborts, 1);
    assert.ok(result.metrics.durationMs >= 40 && result.metrics.durationMs < 500);
    assert.equal((await exec("printf ok")).stdout, "ok");
  }
});

test("explicit agent abort outranks a deadline and invalid timeouts reject", async (t) => {
  const entered = Promise.withResolvers();
  let calls = 0;
  let aborts = 0;
  const { exec, bash } = await agentShell({ read: (_, { signal }) => new Promise((resolve) => {
    calls++;
    signal.addEventListener("abort", () => { aborts++; resolve("late"); }, { once: true });
    entered.resolve();
  }) });
  const controller = new AbortController();
  const pending = exec(waitScript, { signal: controller.signal, timeoutMs: 500 });
  await entered.promise;
  controller.abort();
  const aborted = await pending;
  checkCancelled(aborted, "aborted");
  t.diagnostic(`abort after entry took ${aborted.metrics.durationMs.toFixed(1)} ms`);
  assert.equal(aborts, 1);
  checkCancelled(await exec(waitScript, { timeoutMs: 0, signal: controller.signal }), "aborted");
  checkCancelled(await exec(waitScript, { timeoutMs: 0 }), "deadline");
  for (const timeoutMs of [-1, 1.5, Infinity, NaN, 2 ** 53, null, "1"]) {
    await assert.rejects(exec(waitScript, { timeoutMs }), { message: "timeoutMs must be a nonnegative safe integer", name: "TypeError" });
  }
  assert.equal(calls, 1);
  assert.equal((await bash.exec("pwd")).stdout, "/input\n");
  const ordinary = await new Bash().exec(waitScript, { timeoutMs: 0 });
  assert.equal(ordinary.exitCode, 124);
  assert.equal(Object.hasOwn(ordinary, "metrics"), false);
});

test("agent deadlines bound pending setup without stopping shared initialization", async () => {
  const { nodeKernelModule } = await import("../host/node/load.js");
  const load = Promise.withResolvers();
  const loader = { syncModule: () => null, asyncModule: () => load.promise };
  let calls = 0;
  const { exec } = await agentShell({ read: async () => { calls++; return "ok"; } }, loader);
  const module = nodeKernelModule();
  const fallback = setTimeout(() => load.resolve(module), 300);
  try {
    const result = await exec(waitScript, { timeoutMs: 20 });
    checkCancelled(result, "deadline");
    assert.equal(calls, 0);
    assert.ok(result.metrics.durationMs < 200, `waited ${result.metrics.durationMs} ms for setup`);
  } finally {
    clearTimeout(fallback);
    load.resolve(module);
  }
  assert.equal((await exec(waitScript)).stdout, '{"key":"wait","value":"ok"}\n');
  assert.equal(calls, 1);
});

test("a safe-integer timeout beyond the timer range stays a future deadline", async () => {
  const { exec } = await agentShell({
    executionLimits: { maxExecutionTimeMs: Number.MAX_SAFE_INTEGER },
    read: () => new Promise((resolve) => setTimeout(() => resolve("ready"), 15)),
  });
  const result = await exec(waitScript, { timeoutMs: Number.MAX_SAFE_INTEGER });
  assert.equal(result.stdout, '{"key":"wait","value":"ready"}\n');
  checkMetrics(result, "completed");
});

test("overlapping deadlines ignore uncooperative fulfillment and rejection", { timeout: 5_000 }, async (t) => {
  const first = { entered: Promise.withResolvers(), pending: Promise.withResolvers(), aborts: 0 };
  const second = { entered: Promise.withResolvers(), pending: Promise.withResolvers(), aborts: 0 };
  const { exec } = await agentShell({
    executionLimits: { maxExecutionTimeMs: 2_000, maxExtensionCleanupTimeMs: 25 },
    read: ({ key }, { signal }) => {
      if (key === "next") return Promise.resolve("usable");
      const port = key === "first" ? first : second;
      assert.equal(port.signal, undefined);
      port.signal = signal;
      signal.addEventListener("abort", () => { port.aborts++; }, { once: true });
      port.entered.resolve();
      return port.pending.promise;
    },
  });
  await exec("pwd");
  const short = exec(`mcp_read '{"key":"first"}'`, { timeoutMs: 50 });
  const long = exec(`mcp_read '{"key":"second"}'`, { timeoutMs: 220 });
  await Promise.all([first.entered.promise, second.entered.promise]);
  const a = await short;
  checkCancelled(a, "deadline");
  assert.equal(second.signal.aborted, false);
  const b = await long;
  checkCancelled(b, "deadline");
  assert.deepEqual([first.aborts, second.aborts], [1, 1]);
  assert.ok(a.metrics.durationMs < 500 && b.metrics.durationMs < 500);
  t.diagnostic(`uncooperative waits including cleanup: ${a.metrics.durationMs.toFixed(1)}, ${b.metrics.durationMs.toFixed(1)} ms`);
  first.pending.resolve("late");
  second.pending.reject(new Error("late rejection"));
  assert.equal((await exec(`mcp_read '{"key":"next"}'`)).stdout, '{"key":"next","value":"usable"}\n');
});

test("ordinary exec preserves the environment overlay on cancellation", async () => {
  const bash = new Bash();
  const options = { env: { EXTRA: "value" }, signal: AbortSignal.abort() };
  const result = await bash.exec("pwd", options);
  assert.deepEqual(result, bash.execSync("pwd", options));
});

test("a forAgent shell refuses execSync and later command registration", async () => {
  const bash = forAgent({ files: { "/input/a": "x" }, read: async () => null });
  for (const ready of [false, true]) {
    if (ready) await bash.fs.stat("/scratch");
    assert.throws(() => bash.execSync("pwd"), AsyncCapabilityError);
    assert.throws(() => bash.registerCommand({ name: "extra", execute: () => ({ stdout: "", stderr: "", exitCode: 0 }) }),
      { name: "TypeError", message: "invalid agent option" });
  }
  assert.deepEqual(bash.getCommandNames(), ["cat", "grep", "ls", "printf", "pwd"]);
  assert.equal((await bash.exec("pwd")).stdout, "/input\n");
});

test("a plain Bash.exec ignores an injected preflight option", async () => {
  let calls = 0;
  const preflight = function* () { calls++; return { result: { stdout: "hijacked", stderr: "", exitCode: 0, env: {} } }; };
  const bash = new Bash();
  const result = await bash.exec("echo hi", { preflight, meter: {} });
  assert.deepEqual([result.stdout, result.stderr, result.exitCode, calls], ["hi\n", "", 0, 0]);
  assert.equal(Object.hasOwn(result, "metrics"), false);
});
