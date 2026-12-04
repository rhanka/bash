import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

test("the internal read adapter only sends a decoded key and a bounded revocable port", async () => {
  const { createAgentRead } = await import("../host/core/facade.js");
  const calls = [];
  const command = createAgentRead(async (args, options) => {
    calls.push([args, options]);
    if (args.key === "missing") return null;
    if (args.key === "failed") throw new Error("private");
    if (args.key === "large") return "é".repeat(129);
    if (args.key === "edge") return "é".repeat(114) + '"';
    if (args.key === "next") return "é".repeat(114) + '"!';
    return "café";
  });
  assert.equal(command.trusted, false);
  const bash = new Bash({ customCommands: [command] });
  const exec = async (script, expected) => {
    const { stdout, stderr, exitCode } = await bash.exec(script, { rawScript: true });
    assert.deepEqual([stdout, stderr, exitCode], expected);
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
});

async function agentShell(options = {}, loader) {
  const { createFacade } = await import("../host/core/facade.js");
  const { nodeLoader } = await import("../host/node/load.js");
  return createFacade(loader ?? nodeLoader).createAgentShell({ files: {}, read: async () => null, ...options });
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
