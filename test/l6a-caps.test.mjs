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
