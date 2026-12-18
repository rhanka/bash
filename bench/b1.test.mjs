import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { M3B, m3bProgram } from "./b1.mjs";

function engine(code) {
  const source = `export class Bash { async exec(script) { ${code} } }`;
  return JSON.stringify("data:text/javascript," + encodeURIComponent(source));
}

function child(program, error) {
  const { status, stdout, stderr } = spawnSync(process.execPath,
    ["--input-type=module", "--eval", program], { encoding: "utf8", timeout: 5000 });
  if (error) {
    assert.notEqual(status, 0);
    assert.match(stderr, error);
    assert.equal(stdout, "");
  } else {
    assert.equal(status, 0, stderr);
    return JSON.parse(stdout);
  }
}

test("M3b uses 1000 literal words for F and the arithmetic loop for W", () => {
  const words = /^for i in ([0-9 ]+); do true; done$/.exec(M3B.F)[1].split(" ");
  assert.equal(words.length, 1000);
  words.forEach((word, i) => assert.equal(word, String(i + 1)));
  assert.equal(M3B.W, "i=0; while [[ $i != 1000 ]]; do i=$((i+1)); done");
  assert.throws(() => m3bProgram('"x"', "toString"), /unknown M3b/);
});

const success = '{ stdout: "", stderr: "", exitCode: 0, env: { i: "1000" } }';

for (const form of ["F", "W"]) {
  test(`M3b${form} reuses one shell, discards 20 warmups and meets both sampling floors`, () => {
    const ms = form === "F" ? 1 : 3;
    const url = engine(`
      if (script !== ${JSON.stringify(M3B[form])}) throw Error("wrong loop");
      this.calls = (this.calls ?? 0) + 1;
      globalThis.clock += this.calls <= 20 ? 100 : ${ms};
      return ${success};`);
    const result = child("globalThis.clock = 0; globalThis.performance = { now: () => clock };\n" + m3bProgram(url, form));
    const count = ms === 1 ? 2000 : 1000;
    assert.deepEqual(result.samples, Array(count).fill(ms));
    assert.equal(result.elapsed, count * ms);
  });

  test(`M3b${form} rejects silent zero work even after a successful warmup`, () => {
    const url = engine(`
      this.calls = (this.calls ?? 0) + 1;
      return this.calls <= 20 ? ${success} : {stdout:"", stderr:"", exitCode:0, env:{i:"0"}};`);
    child(m3bProgram(url, form), /did not finish 1000/);
  });
}

test("M3b rejects missing results, wrong streams, status, counter and a stopped clock", () => {
  for (const bad of ["null", '{stdout:"x"}', '{stderr:"warning"}', "{exitCode:1}"]) {
    const url = engine(bad === "null" ? "return null" : `return {...${success}, ...${bad}}`);
    child(m3bProgram(url, "F"), /oracle mismatch/);
  }
  child(m3bProgram(engine(`return {...${success}, env:{}}`), "W"), /did not finish/);
  const program = m3bProgram(engine(`return ${success}`), "W");
  child("globalThis.performance = { now: () => 1 };\n" + program, /invalid duration/);
});
