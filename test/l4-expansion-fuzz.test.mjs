import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";

function makeRng(seed) {
  let state = seed;
  const mask = (1n << 64n) - 1n;
  return () => {
    let x = state;
    x ^= x >> 12n;
    x = (x ^ (x << 25n)) & mask;
    x ^= x >> 27n;
    state = x;
    return Number(((x * 0x2545_F491_4F6C_DD1Dn) & mask) >> 32n);
  };
}

const SETUP = [
  "x=abc ", "IFS=: ", "IFS=' ' ", "IFS= ", "a=(1 '2 3' x) ", "declare -A m=([k]=v [z]=w) ",
  ": > /f1 ", ": > /f2 ", "shopt -s extglob ", "shopt -s nullglob ", "shopt -s failglob ",
  "shopt -s globstar ", "set -f ", "set -u ", "v='a b:c' ", "p='\\u@\\h \\W' ",
];
const ATOMS = [
  "$x", "${x:-d}", "${x:=e}", "${u:+y}", "${#x}", "${x:1:2}", "${x#a}", "${x%%c}", "${x//b/B}",
  "${x^^}", "${x~~}", "${x@Q}", "${x@P}", "${p@P}", "${!x}", "${a[@]@K}", "${m[@]@k}", "${!a[@]}",
  "${!m*}", "\"${a[@]}\"", "$*", "\"$@\"", "$((1+2*3))", "$((x++))", "$(( a[1] ))", "$(echo s)",
  "`echo t`", "$(echo $(echo n))", "<(echo p)", "{1..4}", "{a,b}{c,d}", "/f*", "/f[12]", "/*/",
  "/**/f1", "@(a|b)*", "~", "~/z", "'q $x'", "\"d $v\"", "$'\\x41'", "$v", "${v//[: ]/_}",
  "${a[1]:-n}", "${m[k]}", "${unset?msg}",
];
const CMDS = ["echo ", "x=", "a+=(", "for i in ", "cat < ", "echo > /o ", ": ", "y=$(( "];

test("seeded expansion fuzz (>= 2500 scripts, 0 traps or hangs, < 3 s, healthy after each)", () => {
  const next = makeRng(0x5345_4E54_4C34_465An);
  const pick = (list) => list[next() % list.length];
  const scripts = [];
  for (let i = 0; i < 2500; i++) {
    let s = "";
    for (let j = next() % 3; j > 0; j--) s += pick(SETUP) + "; ";
    const cmd = pick(CMDS);
    s += cmd;
    for (let j = (next() % 4) + 1; j > 0; j--) s += pick(ATOMS) + " ";
    if (cmd === "a+=(") s += ")";
    if (cmd === "for i in ") s += "; do echo $i; done";
    if (cmd === "y=$(( ") s += "))";
    if (next() % 4 === 0) {
      const at = next() % s.length;
      s = s.slice(0, at) + pick("${}()[]\"'`$\\*?|&;<>") + s.slice(at + 1);
    }
    scripts.push(s);
  }
  const shell = new Bash({
    executionLimitProfile: "hardened",
    executionLimits: { maxCommandCount: 50, maxLoopIterations: 20, maxStringLength: 4096, maxArrayElements: 256, maxGlobOperations: 200, maxSubstitutionDepth: 4 },
  });
  shell.execSync(": > /f1; : > /f2");
  const t0 = performance.now();
  for (const [i, script] of scripts.entries()) {
    const r = shell.execSync(script);
    assert.equal(typeof r.exitCode, "number", `script ${i}`);
    assert.ok(r.exitCode !== 126 || r.stderr !== "", `script ${i}: silent 126 ${JSON.stringify(script)}`);
    assert.equal(shell.execSync("echo ok").stdout, "ok\n", `unhealthy after ${i}: ${JSON.stringify(script)}`);
  }
  const ms = performance.now() - t0;
  console.log(`# l4-expansion-fuzz: ${scripts.length} scripts in ${ms.toFixed(0)} ms`);
  assert.ok(ms < 3000, `${scripts.length} scripts took ${ms.toFixed(0)} ms`);
});
