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

test("printf rejects a long %s at the output cap under tight live memory", async () => {
  const bash = new Bash({ executionLimits: { maxOutputSize: 1, maxLiveBytes: 180_000 } });
  const options = { env: { VALUE: "x".repeat(50_000) } };
  await expectExec(bash, 'printf "%c" "$VALUE"', ["x", "", 0], options);
  await expectExec(bash, 'printf "%s" "$VALUE"',
    ["", "bash: pipeline: total output size exceeded (>1 bytes), increase executionLimits.maxOutputSize\n", 126], options);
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

for (const spec of ["s", "c", "b", "d"]) {
  test(`printf yields while padding a %${spec} field under one-unit fuel`, async () => {
    const script = `printf '%*${spec}' "$WIDTH" 7`;
    const narrowBytes = [];
    const narrow = oneUnitFuel({}, narrowBytes);
    await expectExec(narrow.bash, script, ["7", "", 0], { env: { WIDTH: "1" } });
    assert.deepEqual(Buffer.concat(narrowBytes), Buffer.from("7"));
    const wideBytes = [];
    const wide = oneUnitFuel({}, wideBytes);
    const spaces = " ".repeat(99_999);
    await expectExec(wide.bash, script, [spaces + "7", "", 0], { env: { WIDTH: "100000" } });
    assert.deepEqual(Buffer.concat(wideBytes), Buffer.from(spaces + "7"));
    assert.ok(wide.yields > narrow.yields, "wider fields add fuel yields");
    await expectExec(wide.bash, `printf '%*${spec}|%s' "$WIDTH" 7 end`,
      ["7" + spaces + "|end", "", 0], { env: { WIDTH: "-100000" } });
  });

  test(`printf charges work for %${spec} padding`, async () => {
    const bash = new Bash({ executionLimits: { maxWorkUnits: 256 } });
    const script = `printf '%*${spec}' "$WIDTH" 7`;
    await expectExec(bash, script, ["7", "", 0], { env: { WIDTH: "000001" } });
    await expectExec(bash, script, ["", "bash: execution: aggregate work limit exceeded (256)\n", 126], { env: { WIDTH: "100000" } });
  });
}

test("printf yields and charges work for numeric zero padding", async () => {
  const control = oneUnitFuel();
  const script = 'printf "$FMT" -7';
  await expectExec(control.bash, script, ["-07", "", 0], { env: { FMT: "%03d" } });
  for (const [FMT, zeros] of [["%0100000d", 99_998], ["%.100000d", 99_999]]) {
    const probe = oneUnitFuel();
    await expectExec(probe.bash, script, ["-" + "0".repeat(zeros) + "7", "", 0], { env: { FMT } });
    assert.ok(probe.yields > control.yields, FMT);
    await expectExec(new Bash({ executionLimits: { maxWorkUnits: 256 } }), script,
      ["", "bash: execution: aggregate work limit exceeded (256)\n", 126], { env: { FMT } });
  }
});

test("printf resumes operand escape and quoting scans under one-unit fuel", async () => {
  const script = 'printf "$FMT" "$VALUE" end';
  const hex = "\\xf0\\x9f\\x98\\x80".repeat(1_024);
  for (const [FMT, VALUE, expected] of [
    ["%b|%s", hex + "\\xc3\\x28\\cignored", "😀".repeat(1_024) + "Ã("],
    ["%q|%s", "a".repeat(16_384) + "\t", "$'" + "a".repeat(16_384) + "\\t'|end"],
  ]) {
    const control = oneUnitFuel();
    await expectExec(control.bash, script, [VALUE[0], "", 0], { env: { FMT: "%c%.0s", VALUE } });
    const probe = oneUnitFuel();
    await expectExec(probe.bash, script, [expected, "", 0], { env: { FMT, VALUE } });
    assert.ok(probe.yields > control.yields, FMT);
  }
});

test("printf resumes long flags, precision digits, and modifiers under one-unit fuel", async () => {
  const directive = "%" + "-".repeat(8_192) + "." + "0".repeat(8_192) + "1" + "l".repeat(8_192) + "s";
  const script = 'printf "$FMT" "$VALUE" x';
  const control = oneUnitFuel();
  await expectExec(control.bash, script, ["", "", 0], { env: { FMT: "%b" + directive, VALUE: "\\c" } });
  const probe = oneUnitFuel();
  await expectExec(probe.bash, script, ["\\cx", "", 0], { env: { FMT: "%s" + directive, VALUE: "\\c" } });
  assert.ok(probe.yields > control.yields, "the same format needs extra fuel when its directive is reached");
});

test("printf resumes dynamic sizes, numeric values, and time rendering", async () => {
  const zeros = "0".repeat(16_384);
  const value = zeros + "7";
  const control = oneUnitFuel();
  const script = 'printf "$FMT" "$VALUE"';
  await expectExec(control.bash, script, ["0", "", 0], { env: { FMT: "%c", VALUE: value } });
  for (const [FMT, expected] of [["%d", "7"], ["%.1f", "7.0"]]) {
    const probe = oneUnitFuel();
    await expectExec(probe.bash, script, [expected, "", 0], { env: { FMT, VALUE: value } });
    assert.ok(probe.yields > control.yields, FMT);
  }
  await expectExec(control.bash, 'printf "%*.*s" "$WIDTH" "$PRECISION" abc',
    ["    ab", "", 0], { env: { WIDTH: zeros + "6", PRECISION: zeros + "2" } });
  const literal = "x".repeat(8_192);
  await expectExec(control.bash, script, [literal + " +0500|end", "", 0], {
    env: { FMT: "%(" + literal + " %z)T|end", VALUE: value, TZ: "Etc/GMT-" + zeros + "5" },
  });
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

function oneUnitFuel(options, stdout) {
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
      if (stdout) {
        const takeStdout = engine.Fiber.prototype.takeStdout;
        engine.Fiber.prototype.takeStdout = function (max) {
          const chunk = takeStdout.call(this, max);
          if (chunk.length > 0) stdout.push(Buffer.from(chunk));
          return chunk;
        };
      }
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
