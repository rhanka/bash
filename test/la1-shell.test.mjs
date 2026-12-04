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
