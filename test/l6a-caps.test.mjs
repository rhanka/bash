import assert from "node:assert/strict";
import { test } from "node:test";
import { bash as kernelBash } from "./kt.mjs";

const files = {
  "/big.sh": "echo 01234567890123456789012345\n",
  "/a.sh": "eval '. /b.sh'\n",
  "/b.sh": "/mybin/c.sh\n",
  "/mybin/c.sh": { content: "#!/bin/sh\n. /a.sh\n", mode: 493 },
  "/mybin/self.sh": { content: "/mybin/self.sh\n", mode: 493 },
  "/mybin/oversrc.sh": { content: "echo 01234567890123456789012345\n", mode: 493 },
};

for (const [script, limit, value, label] of [
  ["eval 'echo 0123456' '789012345678'", "maxStringLength", 24, "eval"],
  ['eval "$A" "$B"', "maxSourceBytes", 24, "eval"],
  [". /big.sh", "maxStringLength", 24, "source"],
  [". /big.sh", "maxSourceBytes", 28, "source"],
  [". /a.sh", "maxSourceDepth", 7, "/mybin/c.sh"],
  ["/mybin/self.sh", "maxSourceDepth", 5, "/mybin/self.sh"],
  ["/mybin/oversrc.sh", "maxStringLength", 24, "/mybin/oversrc.sh"],
  ["/mybin/oversrc.sh", "maxSourceBytes", 28, "/mybin/oversrc.sh"],
]) {
  test(`L6a-3 bounds ${script} at ${limit}`, async () => {
    let done;
    const bash = kernelBash({ files, env: { A: "echo 0123456", B: "789012345678" }, executionLimitProfile: "normal", executionLimits: { [limit]: value } }, {
      onEngine({ Fiber }) {
        const run = Fiber.prototype.run;
        Fiber.prototype.run = function (...args) {
          const step = run.apply(this, args);
          if (step.tag === "done") done = step.val;
          return step;
        };
      },
    });
    const result = await bash.exec(script);
    assert.equal(result.exitCode, 126);
    assert.equal(done.limitName, limit);
    assert.equal(result.stdout, "");
    assert.ok(result.stderr.startsWith(`bash: ${label}:`), result.stderr);
    assert.equal((await bash.exec("echo alive")).stdout, "alive\n");
  });
}

test("eval keeps 10,000 runtime frames on the VM stack", async () => {
  const script = 'd=0; rec=\'((d++)); if ((d==10000)); then eval "echo reached:$d"; else eval "$rec"; fi\'; eval "$rec"';
  for (const [maxSourceDepth, exitCode] of [[10001, 0], [10000, 126]]) {
    const bash = kernelBash({ executionLimitProfile: "normal", executionLimits: {
      maxSourceDepth, maxCommandCount: 50000, maxWorkUnits: 5000000,
    } });
    const result = await bash.exec(script);
    assert.equal(result.exitCode, exitCode, result.stderr);
    assert.equal(result.stdout, exitCode === 0 ? "reached:10000\n" : "");
    assert.equal(result.env.d, "10000");
  }
});

test("10,000 executable child scripts return through VM frames", async () => {
  const content = '((++d)); if ((d==10000)); then echo reached:$d; else /r; fi';
  const bash = kernelBash({
    files: { "/r": { content, mode: 493 } },
    executionLimitProfile: "normal",
    executionLimits: { maxSourceDepth: 10001, maxCommandCount: 50000, maxWorkUnits: 5000000 },
  });
  const child = await bash.exec("export d=0; /r");
  assert.equal(child.exitCode, 0, child.stderr);
  assert.equal(child.stdout, "reached:10000\n");
  assert.equal(child.env.d, "0");
});

test("L6a-4 stream limits keep prior bindings and permit another exec", async () => {
  const cases = [
    ["exec 3</lines; exec 4<&3; read -u 3 v; read -u 4 v", "maxStringLength", "read", "ok"],
    ["read -a a <<< '1 2 3 4'", "maxArrayElements", "array element"],
    ["mapfile a </lines", "maxStringLength", "mapfile"],
    ["mapfile a </four", "maxArrayElements", "mapfile"],
    ["a=([0]=p [1]=q); mapfile -O 2 a <<< $'r\\ns'", "maxArrayElements", "mapfile"],
  ];
  for (const [script, limit, prefix, prior] of cases) {
    const bash = kernelBash({
      files: { "/lines": "ok\n0123456789abcdef\nafter\n", "/four": "1\n2\n3\n4\n" },
      executionLimitProfile: "normal",
      executionLimits: { maxStringLength: 12, maxArrayElements: 3 },
    });
    const r = await bash.exec(script);
    assert.equal(r.exitCode, 126, script);
    assert.match(r.stderr, new RegExp(`^bash: ${prefix}`), limit);
    assert.equal(r.env.v, prior, script);
    assert.equal((await bash.exec("echo ok")).stdout, "ok\n");
  }
});
