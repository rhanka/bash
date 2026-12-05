// L7a gate 3 (d), spec 5.4.4: a fiber reading a lazy stub sends `lazy-file`; the driver streams the provider's
// bytes back through the `body` channel, or publishes them on a kernel volume served as a host mount.
import { test } from "node:test";
import assert from "node:assert/strict";
import { AsyncCapabilityError } from "../host/index.js";
import { INTERNAL, InMemoryFs, bash, countKernelCalls, internal } from "./kt.mjs";

const LIMITS = { maxStringLength: 8 << 20, maxOutputSize: 8 << 20 };

function provider(value) {
  const p = () => { p.calls++; return value; };
  p.calls = 0;
  return p;
}

test("a 2.5 MiB lazy payload streams in three body chunks, then reads synchronously", async () => {
  const load = provider("y".repeat(2_621_440));
  const { state, hooks } = countKernelCalls();
  const host = [];
  const b = bash({ files: { "/lazy.txt": load }, executionLimits: LIMITS }, { ...hooks, onHostCall: (req) => host.push(req.tag) });
  const r = await b.exec("__vfs read /lazy.txt");
  assert.equal(r.exitCode, 0, r.stderr);
  assert.equal(r.stdout.length, 2_621_440);
  assert.deepEqual(host, ["lazy-file"]);
  const pushes = state.names.filter((n) => n === "Fiber.pushCallData").length;
  assert.equal(pushes, 3);
  assert.ok(state.maxList <= 1 << 20);
  host.length = 0;
  const again = b.execSync("__vfs read /lazy.txt");
  assert.equal(again.stdout.length, 2_621_440);
  assert.deepEqual(host, [], "zero host crossings once materialized");
  assert.equal(load.calls, 1);
});

test("execSync on an unmaterialized stub throws AsyncCapabilityError and leaves the shell usable", async () => {
  const load = provider("late\n");
  const b = bash({ files: { "/f": load } });
  await b.exec("true");
  assert.throws(() => b.execSync("__vfs read /f"), AsyncCapabilityError);
  assert.equal((await b.exec("__vfs read /f")).stdout, "late\n");
  assert.equal(b.execSync("__vfs read /f").stdout, "late\n");
  assert.equal(load.calls, 1);
});

test("a stub on a separately stored volume is published there and the request is retried", async () => {
  const load = provider("volume\n");
  const fs = new InMemoryFs({ "/l": load }, { [INTERNAL]: { hooks: internal() } });
  const host = [];
  const b = bash({ fs }, { onHostCall: (req) => host.push(req.tag) });
  const r = await b.exec("__vfs read /l");
  assert.equal(r.stdout, "volume\n", r.stderr);
  assert.deepEqual(host, ["fs-batch", "lazy-file", "fs-batch"]);
  assert.equal(await fs.readFile("/l"), "volume\n");
  assert.equal((await b.exec("__vfs stat /l")).stdout.split(" ").slice(0, 3).join(" "), "file 644 7");
  assert.equal(load.calls, 1);
});

test("provider failures surface as kernel errors and keep the stub retryable", async () => {
  let n = 0;
  const flaky = () => { if (++n === 1) throw new Error("boom"); return "ok"; };
  const b = bash({ files: { "/num": () => 42, "/nul": () => null, "/flaky": flaky } });
  assert.equal((await b.exec("__vfs read /num")).stderr, "err:no-space\n");
  assert.equal((await b.exec("__vfs read /nul")).stderr, "err:io\n");
  assert.equal((await b.exec("__vfs read /flaky")).stderr, "err:io\n");
  assert.equal((await b.exec("__vfs read /flaky")).stdout, "ok");
  assert.equal(n, 2);
});
