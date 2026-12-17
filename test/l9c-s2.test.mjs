import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";

const INTERNAL = Symbol.for("@sentropic/bash.internal");

test("lazy reads resume in order and the first error protects later operands", async () => {
  const reads = [];
  const lazy = (name, text) => async () => { reads.push(name); return text; };
  const bash = new Bash({ files: {
    "/a": lazy("a", "first\0"),
    "/b": lazy("b", "\0second"),
    "/c": lazy("c", "unreachable"),
  } });
  const r = await bash.exec("strings /a -td /b /missing /c /missing2");
  assert.deepEqual(reads, ["a", "b"]);
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], [
    "      0 first\n      1 second\n", "strings: /missing: No such file or directory\n", 1,
  ]);
});

test("a dash rereads stdin, and short runs cannot span input boundaries", async () => {
  const bash = new Bash({ files: { "/a": "abc", "/b": "def" } });
  const r = await bash.exec("strings /a /b - -to -", { stdin: "abc\nxyz\ndefg" });
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["     10 defg\n     10 defg\n", "", 0]);
});

function limited(executionLimits) {
  const last = {};
  const bash = new Bash({
    executionLimitProfile: "contain", executionLimits,
    files: { "/a": "a".repeat(32), "/b": "b".repeat(32) },
    [INTERNAL]: { onEngine({ Fiber }) {
      const run = Fiber.prototype.run;
      Fiber.prototype.run = function (fuel) {
        const step = run.call(this, fuel);
        if (step.tag === "done") last.limit = step.val.limitName;
        return step;
      };
    } },
  });
  return { bash, last };
}

for (const [limit, size] of [["maxInputBytes", 64], ["maxOutputSize", 82], ["maxStringLength", 82]]) {
  test(`strings enforces ${limit} at the byte boundary before flushing`, async () => {
    const script = "strings -tx /a /b";
    const exact = await limited({ [limit]: size }).bash.exec(script);
    assert.equal(exact.exitCode, 0, exact.stderr);
    assert.equal(exact.stdout, "      0 " + "a".repeat(32) + "\n      0 " + "b".repeat(32) + "\n");
    const { bash, last } = limited({ [limit]: size - 1 });
    const over = await bash.exec(script);
    assert.deepEqual([over.exitCode, last.limit, over.stdout], [126, limit, ""]);
    assert.equal((await bash.exec("strings /a")).stdout, "a".repeat(32) + "\n");
  });
}

test("aggregate input counts every dash and work exhaustion is typed", async () => {
  const { bash, last } = limited({ maxInputBytes: 63 });
  const r = await bash.exec("strings - -", { stdin: "a".repeat(32) });
  assert.deepEqual([r.exitCode, last.limit, r.stdout], [126, "maxInputBytes", ""]);
  const work = limited({ maxWorkUnits: 200 });
  const exhausted = await work.bash.exec("strings -1", { stdin: "a\0".repeat(1000) });
  assert.deepEqual([exhausted.exitCode, work.last.limit, exhausted.stdout], [126, "maxWorkUnits", ""]);
});

test("binary separators, TAB, space and tilde are independent of encoding mode", async () => {
  const bytes = Uint8Array.from({ length: 256 }, (_, i) => i);
  const bash = new Bash({ files: { "/raw": bytes } });
  const want = "      9 \t\n     20 " + String.fromCharCode(...bytes.slice(32, 127)) + "\n";
  for (const option of ["-es", "-e S"]) {
    const r = await bash.exec(`strings -n1 -tx ${option} /raw`);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [want, "", 0]);
  }
});
