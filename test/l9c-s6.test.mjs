import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, InMemoryFs } from "../host/index.js";

const INTERNAL = Symbol.for("@sentropic/bash.internal");

function probe(options, tiny = false) {
  const state = { calls: [], yields: 0 };
  const bash = new Bash({ cwd: "/", executionLimitProfile: "normal", ...options,
    [INTERNAL]: {
      onHostCall(req) {
        state.calls.push(req.tag === "fs-batch" ? req.val.ops[0].tag : req.tag);
      },
      onEngine(engine) {
        const proto = engine.Fiber.prototype;
        const run = proto.run;
        proto.run = function (fuel) {
          const result = run.call(this, tiny ? 1n : fuel);
          if (result.tag === "out-of-fuel") state.yields++;
          if (result.tag === "done") state.limit = result.val.limitName;
          return result;
        };
      },
    },
  });
  return { bash, state };
}

test("file charges aggregate reads and checks all output before flushing", async () => {
  const files = { "/big": "x".repeat(65536), "/one": "y" };
  for (const [name, cap, script, expected] of [
    ["maxInputBytes", 65536, "file big", "big: ASCII text\n"],
    ["maxInputBytes", 65537, "file one big", "one: ASCII text\nbig: ASCII text\n"],
    ["maxStringLength", 64, "file big big big big", "big: ASCII text\n".repeat(4)],
    ["maxOutputSize", 32, "file big one", "big: ASCII text\none: ASCII text\n"],
  ]) {
    const run = (n) => probe({ files, executionLimits: { [name]: n } });
    const ok = await run(cap).bash.exec(script);
    assert.deepEqual([ok.exitCode, ok.stdout, ok.stderr], [0, expected, ""]);
    const { bash, state } = run(cap - 1);
    const over = await bash.exec(script);
    assert.deepEqual([over.exitCode, state.limit, over.stdout], [126, name, ""]);
  }
});

test("file resumes stat, readlink and each chunk of a lazy mounted file", async () => {
  let loads = 0;
  const fs = new InMemoryFs({ "/f": () => { loads++; return "z".repeat(600); } });
  await fs.symlink("f", "/link");
  const { bash, state } = probe({ fs }, true);
  const result = await bash.exec("file link; file --dereference link");
  assert.deepEqual([result.exitCode, result.stdout, result.stderr],
    [0, "link: symbolic link to f\nlink: ASCII text\n", ""]);
  assert.equal(loads, 1);
  assert.deepEqual(state.calls,
    ["stat", "lstat", "read-link", "stat", "stat", "lazy-file", "stat", "read-file", "read-file"]);
});

test("file meters local lazy reads with tiny fuel and preserves operand order", async () => {
  const { bash, state } = probe({ files: { "/f": () => "a".repeat(65536) } }, true);
  const result = await bash.exec("file -bi missing f f");
  assert.deepEqual([result.exitCode, result.stdout, result.stderr],
    [1, "cannot open\ntext/plain\ntext/plain\n", ""]);
  assert.deepEqual(state.calls, ["lazy-file"]);
  assert.ok(state.yields >= 32);
});

test("file releases a suspended read on cancellation", async () => {
  const controller = new AbortController();
  const { bash } = probe({ files: { "/lazy": () => {
    controller.abort();
    return "x".repeat(32768);
  }, "/ok": "hi" } }, true);
  const result = await bash.exec("file ok lazy", { signal: controller.signal });
  assert.deepEqual([result.exitCode, result.stdout], [124, ""]);
  assert.equal((await bash.exec("file ok")).stdout, "ok: ASCII text\n");
});

test("file scans text across chunk boundaries and resets its classifier per path", async () => {
  const files = {
    "/crlf": "a".repeat(511) + "\r\né",
    "/exact": "a".repeat(1024),
    "/code.js": "#!/usr/bin/env sh -e\n",
    "/empty.rs": "",
    "/plain.zip": "\0\x01\x02\x03",
  };
  const { bash } = probe({ files }, true);
  const result = await bash.exec("file -b crlf exact code.js empty.rs plain.zip");
  assert.deepEqual([result.exitCode, result.stderr, result.stdout], [0, "",
    "UTF-8 Unicode text, with CRLF line terminators\nASCII text\n" +
    "POSIX shell script, ASCII text executable\nempty\nASCII text\n"]);
});

test("file checks PNG chunk lengths and rejects every truncated prefix", async () => {
  const files = {};
  const expected = [];
  const plain = "text/plain; charset=utf-8";
  for (const chunk of ["IHDR", "IDAT", "CgBI", "acTL"]) {
    const png = Buffer.from("89504e470d0a1a0a0000000d00000000", "hex");
    png.write(chunk, 12);
    for (const length of [0, 12, 13, 14, 0x7fffffff, 0x80000000]) {
      png.writeUInt32BE(length, 8);
      files["/p" + expected.length] = Buffer.from(png);
      const valid = chunk === "IHDR" ? length === 13 : length < 0x80000000;
      expected.push(valid ? (chunk === "acTL" ? "image/apng" : "image/png") : plain);
    }
    png.writeUInt32BE(13, 8);
    for (let i = 0; i < png.length; i++) {
      files["/p" + expected.length] = png.subarray(0, i);
      expected.push(i ? plain : "inode/x-empty");
    }
  }
  const names = expected.map((_, i) => "p" + i).join(" ");
  const result = await new Bash({ cwd: "/", files }).exec("file -bi " + names);
  assert.deepEqual([result.exitCode, result.stderr, result.stdout], [0, "", expected.join("\n") + "\n"]);
});

test("file samples high bytes through offset 8191 and scans later line endings", async () => {
  const { bash } = probe({ files: {
    "/inside": "a".repeat(8191) + "é",
    "/outside": "a".repeat(8192) + "é\r",
    "/code.JS": "x".repeat(8703) + "\r\n",
  } }, true);
  const result = await bash.exec("file -b inside outside code.JS");
  assert.deepEqual([result.exitCode, result.stdout, result.stderr], [0,
    "UTF-8 Unicode text\nASCII text, with CR line terminators\n" +
    "JavaScript source, with CRLF line terminators\n", ""]);
});

test("file propagates a work limit and leaves the shell reusable", async () => {
  const files = { "/ok": "ok", "/big": "x".repeat(65536) };
  const { bash, state } = probe({ files, executionLimits: { maxWorkUnits: 100 } }, true);
  const limited = await bash.exec("file ok big");
  assert.deepEqual([limited.exitCode, state.limit, limited.stdout], [126, "maxWorkUnits", ""]);
  assert.equal((await bash.exec("file ok")).stdout, "ok: ASCII text\n");
});

test("file reads link text without touching the target and follows only on request", async () => {
  let calls = 0;
  const { bash } = probe({ files: { "/lazy": () => { calls++; return "hi"; } } });
  await bash.fs.symlink("lazy", "/link");
  await bash.fs.symlink("absent", "/dangling");
  assert.equal((await bash.exec("file -b link dangling")).stdout,
    "symbolic link to lazy\nsymbolic link to absent\n");
  assert.equal(calls, 0);
  const result = await bash.exec("file -biL dangling link");
  assert.deepEqual([result.exitCode, result.stdout, result.stderr, calls],
    [1, "cannot open\ntext/plain\n", "", 1]);
});
