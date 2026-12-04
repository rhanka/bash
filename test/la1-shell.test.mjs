import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Bash } from "../host/index.js";

async function expectExec(bash, script, expected, options) {
  const { stdout, stderr, exitCode } = await bash.exec(script, { rawScript: true, ...options });
  assert.deepEqual([stdout, stderr, exitCode], expected, script);
}

test("pwd prints the shell cwd and respects command filtering", async () => {
  await expectExec(new Bash({ cwd: "/input" }), "pwd", ["/input\n", "", 0]);
  await expectExec(new Bash({ cwd: "/input", commands: [] }), "pwd",
    ["", "bash: pwd: command not found\n", 127]);
});

function oracle(directory, name, suffix) {
  return JSON.parse(readFileSync(new URL(`./${directory}/la1/${name}.${suffix}.json`, import.meta.url), "utf8"));
}

const quotes = oracle("cases", "quotes", "case");
const quotedResults = oracle("snapshots", "quotes", "snap").steps;
for (const [{ script }, { stdout, stderr, exitCode }] of quotes.steps.map((step, i) => [step, quotedResults[i]])) {
  test(`printf oracle: ${script}`, async () => {
    await expectExec(new Bash({ cwd: quotes.cwd }), script, [stdout, stderr, exitCode]);
  });
}

const cat = oracle("cases", "cat", "case");
const catResults = oracle("snapshots", "cat", "snap").steps;
for (const [i, { script }] of cat.steps.entries()) {
  test(`cat oracle: ${script}`, async () => {
    const { stdout, stderr, exitCode } = catResults[i];
    await expectExec(new Bash({ cwd: cat.cwd, files: cat.files }), script, [stdout, stderr, exitCode]);
  });
}

test("cat continues after errors and reads fd 0", async () => {
  const bash = new Bash({ cwd: cat.cwd, files: cat.files });
  await expectExec(bash, "cat B absent b", ["upper\nlower\n", "cat: absent: No such file or directory\n", 1]);
  await expectExec(bash, "cat", ["", "", 0]);
  await expectExec(bash, "cat", ["café\n", "", 0], { stdin: "café\n" });
  await expectExec(bash, "printf ok | cat", ["ok", "", 0]);
});

test("cat resumes a partial VFS read across one-unit fuel slices", async () => {
  const content = "A".repeat(65_535) + "café\n" + "Z".repeat(4096) + "!";
  let yields = 0;
  const bash = new Bash({
    files: { "/input/large": content },
    [Symbol.for("@sentropic/bash.internal")]: { onEngine(engine) {
      const run = engine.Fiber.prototype.run;
      engine.Fiber.prototype.run = function () {
        const step = run.call(this, 1n);
        if (step.tag === "out-of-fuel") yields++;
        return step;
      };
    } },
  });
  await expectExec(bash, "cat /input/large", [content, "", 0]);
  assert.ok(yields > 1, "the production kernel yielded repeatedly");
});
