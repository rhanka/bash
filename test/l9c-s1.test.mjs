import assert from "node:assert/strict";
import { test } from "node:test";
import { bash, dec, enc, internal, module } from "./kt.mjs";
import { Instance } from "../host/core/instance.js";

test("od keeps a partial block across lazy reads, empty files and repeated stdin", async () => {
  const calls = [];
  const sh = bash({ files: {
    "/a": () => "a".repeat(14), "/empty": "", "/b": () => "BC",
  } }, { onHostCall: r => calls.push(r.tag) });
  const r = await sh.exec("od -t x1 /a /empty - /b -", { stdin: "z" });
  assert.deepEqual([r.exitCode, r.stderr, r.stdout], [0, "",
    "0000000 " + " 61".repeat(14) + " 7a 42\n0000020  43 7a\n0000022\n"]);
  assert.deepEqual(calls, ["lazy-file", "lazy-file"]);
});

test("od stops at the first failure, without fetching subsequent files", async () => {
  let calls = 0;
  const sh = bash({ files: { "/late": () => { calls++; return "late"; } } });
  const r = await sh.exec("od - /absent /late /other", { stdin: "before" });
  assert.deepEqual([calls, r.exitCode, r.stdout, r.stderr],
    [0, 1, "", "od: /absent: No such file or directory\n"]);
});

test("od accepts exact limits and rejects the next byte without partial output", async () => {
  const stdout = "0000000  101 102 101 102\n0000004\n";
  for (const [limit, cap] of [["maxInputBytes", 4], ["maxOutputSize", stdout.length],
    ["maxStringLength", stdout.length]]) {
    for (const over of [0, 1]) {
      let terminal;
      const sh = bash({ executionLimits: { [limit]: cap - over } }, {
        onEngine({ Fiber }) {
          const run = Fiber.prototype.run;
          Fiber.prototype.run = function (...args) {
            const p = run.apply(this, args);
            if (p.tag === "done") terminal = p.val;
            return p;
          };
        },
      });
      const r = await sh.exec("od - -", { stdin: "AB" });
      assert.deepEqual([r.exitCode, r.stdout], over ? [126, ""] : [0, stdout], limit);
      if (over) assert.equal(terminal.limitName, limit);
    }
  }
});

test("od resumes long format lists and multi-chunk output with one unit of fuel", async () => {
  let yields = 0;
  const sh = bash({ files: { "/x": "A".repeat(33) } }, {
    onEngine({ Fiber }) {
      const run = Fiber.prototype.run;
      Fiber.prototype.run = function () {
        const p = run.call(this, 1n);
        if (p.tag === "out-of-fuel") yields++;
        return p;
      };
    },
  });
  const count = 100;
  const r = await sh.exec("od -A n /x" + " -c -t x1".repeat(count));
  const block = n => ("   A".repeat(n) + "\n" + "  41".repeat(n) + "\n").repeat(count);
  assert.deepEqual([r.exitCode, r.stderr], [0, ""]);
  assert.equal(r.stdout, block(16).repeat(2) + block(1));
  assert.ok(yields > 10);
});

test("od cancellation during a suspended read releases earlier inputs", () => {
  const { engine } = new Instance(module, internal());
  engine.configure(2048n * 65536n);
  const vfs = engine.Vfs.create(10_000_000n);
  vfs.mountHost(enc("/host"), 1);
  const shell = engine.Shell.create(vfs, {
    limits: { profile: "micro", overrides: [] }, grants: { customCommands: true, hostFs: true },
    customCommands: [], env: [], cwd: undefined, defaultLayout: false, trace: false, coverage: false,
  });
  const before = engine.usage().used;
  const fiber = engine.Fiber.spawn(shell, undefined, {
    script: enc("od -c - /host/file"), args: [], env: [], replaceEnv: false, rawScript: false,
  });
  fiber.writeStdin(new Uint8Array(32768), true);
  assert.equal(fiber.run(1_000_000n).tag, "host-call");
  assert.ok(engine.usage().used - before > 32768n);
  assert.equal(fiber.cancel("aborted").status, "aborted");
  assert.equal(dec(fiber.takeStdout(65536)), "");
  assert.equal(dec(fiber.takeStderr(65536)), "bash: execution aborted\n");
  assert.ok(engine.usage().used - before < 10000n);
});

test("od preserves all byte values and reprints the address for each block", async () => {
  const bytes = Uint8Array.from({ length: 256 }, (_, i) => i);
  const sh = bash({ files: { "/binary": bytes } });
  const r = await sh.exec("od -t x1 /binary -t o1");
  let expected = "";
  for (let offset = 0; offset < bytes.length; offset += 16) {
    const block = Array.from(bytes.subarray(offset, offset + 16));
    expected += offset.toString(8).padStart(7, "0") + " ";
    expected += block.map(b => " " + b.toString(16).padStart(2, "0")).join("") + "\n";
    expected += "        " + block.map(b => " " + b.toString(8).padStart(3, "0")).join("") + "\n";
  }
  assert.deepEqual([r.exitCode, r.stderr, r.stdout], [0, "", expected + "0000400\n"]);
});
