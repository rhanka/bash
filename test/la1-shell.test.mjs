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

test("printf applies the output cap to formatted bytes and cumulative output", async () => {
  const output = oracle("cases", "output-limit", "case");
  const [{ stdout, stderr, exitCode }] = oracle("snapshots", "output-limit", "snap").steps;
  await expectExec(new Bash({ executionLimits: { maxOutputSize: output.engine.maxOutput } }),
    output.steps[0].script, [stdout, stderr, exitCode]);
  await expectExec(new Bash({ executionLimits: { maxOutputSize: 1 } }), "printf '%s' x", ["x", "", 0]);
});

test("printf yields during format reuse under one-unit fuel", async () => {
  const script = 'printf "$FMT" ' + "café % Z ".repeat(512);
  const control = oneUnitFuel();
  await expectExec(control.bash, script, ["<%>", "", 0], { env: { FMT: "<%%>" } });
  const reuse = oneUnitFuel();
  await expectExec(reuse.bash, script, ["<café><%><Z>".repeat(512), "", 0], { env: { FMT: "<%s>" } });
  assert.ok(reuse.yields > control.yields, "format reuse adds fuel yields for the same script and arguments");
});

test("printf yields while decoding the format under one-unit fuel", async () => {
  const script = 'printf "$FMT" "$VALUE"';
  const prefix = "café".repeat(512);
  const hex = "\\xc3\\xa9".repeat(1024);
  const escaped = prefix + hex + "|" + hex + "\\xff\\n";
  const literal = prefix + "é".repeat(1024) + "|" + "Ã©".repeat(1024) + "ÿ\n";
  const control = oneUnitFuel();
  await expectExec(control.bash, script, [literal, "", 0], { env: { FMT: literal, VALUE: escaped } });
  const decode = oneUnitFuel();
  await expectExec(decode.bash, script, [literal, "", 0], { env: { FMT: escaped, VALUE: literal } });
  assert.ok(decode.yields > control.yields, "the same decoded format takes extra fuel to scan more escape bytes");
});

test("printf yields while scanning a single %s argument under one-unit fuel", async () => {
  const script = 'printf "$FMT" "$VALUE"';
  const value = "A".repeat(63) + "😀café".repeat(512) + "!";
  const control = oneUnitFuel();
  await expectExec(control.bash, script, ["       A", "", 0], { env: { FMT: "%8c", VALUE: value } });
  const scan = oneUnitFuel();
  await expectExec(scan.bash, script, [value, "", 0], { env: { FMT: "%8s", VALUE: value } });
  assert.ok(scan.yields > control.yields, "%s uses extra fuel to scan the same argument");
  const prefix = "A".repeat(63) + "😀café".repeat(400);
  await expectExec(scan.bash, `printf '%*.*s|%s' -${prefix.length + 3} ${prefix.length + 1} "$VALUE" end`,
    [prefix + "\uFFFD  |end", "", 0], { env: { VALUE: value } });
});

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

function oneUnitFuel(options) {
  let yields = 0;
  const bash = new Bash({
    ...options,
    [Symbol.for("@sentropic/bash.internal")]: { onEngine(engine) {
      const run = engine.Fiber.prototype.run;
      engine.Fiber.prototype.run = function () {
        const step = run.call(this, 1n);
        if (step.tag === "out-of-fuel") yields++;
        return step;
      };
    } },
  });
  return { bash, get yields() { return yields; } };
}

test("cat resumes a partial VFS read across one-unit fuel slices", async () => {
  const content = "A".repeat(65_535) + "café\n" + "Z".repeat(4096) + "!";
  const probe = oneUnitFuel({ files: { "/input/large": content } });
  await expectExec(probe.bash, "cat /input/large", [content, "", 0]);
  assert.ok(probe.yields > 1, "the production kernel yielded repeatedly");
});
