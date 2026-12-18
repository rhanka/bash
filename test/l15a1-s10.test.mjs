import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { test } from "node:test";
import { Bash } from "../host/index.js";

test("jq charges stdin replays including bindings and preserves prior output", async () => {
  const bash = new Bash({ executionLimits: { maxInputBytes: 6 } });
  const opts = { stdin: "123" };
  const ok = await bash.exec("jq -c --rawfile s - '[$s,.]' -", opts);
  assert.deepEqual([ok.exitCode, ok.stdout], [0, '["123",123]\n']);
  const fail = await bash.exec("echo pre; jq -c --rawfile s - . - -", opts);
  assert.deepEqual([fail.exitCode, fail.stdout], [126, "pre\n"]);
  assert.match(fail.stderr, /aggregate input size limit exceeded/);
  assert.equal((await bash.exec("jq -n .")).stdout, "null\n");
});

test("jq defers lazy operands under -n and joins raw lines across file boundaries", async () => {
  let reads = 0;
  const prefix = "x".repeat(8191) + "😀";
  const bash = new Bash({ files: {
    "/left": async () => { reads++; return prefix; },
    "/right": "b\r\nc\n",
  } });
  assert.equal((await bash.exec("jq -n . /left")).stdout, "null\n");
  assert.equal(reads, 0);
  const result = await bash.exec("jq -Rr . /left /right");
  assert.deepEqual([result.exitCode, result.stdout, reads], [0, prefix + "b\r\nc\n", 1]);
});

test("jq rolls back later failures after staging several output chunks", async () => {
  const bash = new Bash();
  const stdin = JSON.stringify({ a: "a".repeat(16384) }) + "\n1";
  const result = await bash.exec("echo before; jq -r .a", { stdin });
  assert.deepEqual([result.exitCode, result.stdout], [5, "before\n"]);
  const update = await bash.exec("jq -c 'if . then .a.b += 2 else . end'", {
    stdin: '{"a":{"b":1}}\nfalse\n{"a":{"b":9}}',
  });
  assert.equal(update.stdout, '{"a":{"b":3}}\nfalse\n{"a":{"b":11}}\n');
});

test("L12 B_jq output before redirection", async () => {
  let seed = 0x5eed1234;
  const next = () => seed = (Math.imul(1664525, seed) + 1013904223) >>> 0;
  const items = Array.from({ length: 1000 }, (_, id) => ({
    id, ok: (next() & 1) === 0, group: ["core", "edge", "batch", "io"][next() & 3], cost: 1 + next() % 500,
  }));
  const bash = new Bash({ executionLimitProfile: "normal", files: {
    "/data/items.json": JSON.stringify({ items }) + "\n",
  } });
  const result = await bash.exec("jq -r '.items[] | select(.ok) | .id' /data/items.json");
  assert.deepEqual([result.exitCode, result.stderr, Buffer.byteLength(result.stdout)], [0, "", 1945]);
  assert.equal(createHash("sha256").update(result.stdout).digest("hex"),
    "dfd927b91404fd4295d60e4faca53b7751d3b2f645ec148832649c8b689e4300");
});
