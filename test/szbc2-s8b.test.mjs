// Differential S8b tests: zero analyzeSites, trace and coverage diffs between shipped and candidate (--features bc2).
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { Instance } from "../host/core/instance.js";
import { analyzeSites } from "../host/core/analysis.js";
import { dec, enc, internal } from "./kt.mjs";

const load = (p) => new WebAssembly.Module(readFileSync(p));
const shippedMod = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candMod = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const makeInst = (m) => { const i = new Instance(m, internal()); i.engine.configure(256n << 20n); return i; };
const lims = { maxLiveBytes: 64 << 20, maxHeredocSize: 16384 };
const FUELS = [1n, 7n, 4096n, (1n << 64n) - 1n];

function walkCases(dir) {
  const out = [];
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const p = join(dir, e.name);
    if (e.isDirectory()) out.push(...walkCases(p));
    else if (e.name.endsWith(".case.json")) out.push(p);
  }
  return out.sort();
}
function runExec(engine, script, fuel = FUELS.at(-1)) {
  let fiber, shell, vfs;
  try {
    vfs = engine.Vfs.create(4_000_000n);
    shell = engine.Shell.create(vfs, {
      limits: { profile: "contain", overrides: [] }, grants: {},
      customCommands: [], env: [], defaultLayout: false, trace: true, coverage: true,
    });
    fiber = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false });
    let step = fiber.run(fuel);
    for (let i = 0; i < 5000 && step.tag === "out-of-fuel"; i++) step = fiber.run(fuel);
    if (step.tag !== "done") return { done: false };
    return {
      done: true, exit: step.val.exitCode, out: dec(fiber.takeStdout(65536)), err: dec(fiber.takeStderr(65536)),
      trace: fiber.takeTrace(1024), cov: Array.from(fiber.takeCoverage(4096)),
    };
  } catch { return { done: false }; } finally { for (const h of [fiber, shell, vfs]) try { h?.[Symbol.dispose](); } catch {} }
}

const S8B_SITES = [
  "declare -a P_ARR=(9)", "declare -a ei=() pi=([0]=a [5]='b \"c\"')", "declare -A z=()", "declare arr3=('a b' x)", "echo a=(1 2)",
  "$((08)); echo e1:$?; $((1/0)); echo e2:$?; $((1 + )); echo e4:$?; $((1[2])); echo e5:$?",
  "!(a) ${ x}", ") ${ x}", "pwd; !(a) ${ x}", "echo ${!a[*]}", "echo ${!a[*]-none}", "echo ${!a[@]:-x}",
  "coproc (( 1 ))", "coproc (( 1 + 2 ))", "coproc (( 1; 2 ))", "coproc J (( 1 ))",
  "coproc A=1 !", "coproc A=1 ! ", "coproc A=1 ! pwd", "coproc A=1 if true; then pwd; fi", "coproc A=1 { pwd; }",
  "coproc > /scratch/a if true; then pwd; fi", "coproc > /scratch/a { pwd; }", "coproc A=1 pwd",
  "[[ !(empty) ]]", "echo {a..} {1.5..3} {aa..cc} {1..3} {a..z..2} {a,b}",
  "echo `printf \"a\\tb\"` \"`echo \\\"q\\\"`\"",
  "i\\\nf true; th\\\nen echo ok; f\\\ni; a\\\nb=1; echo $ab",
];

const S8B_COV = [
  "greet() { echo -n \"$1\"; }; greet world",
  "for i in 1 2; do for j in a b; do echo $i$j; continue 2; done; done",
  "for i in 1 2; do break 5; done; echo $?",
  "{ echo n; } < nofile; echo $?",
  "a=(1 2 3 4); a=([3]=x [1]=y); echo ${#a[@]}",
  "x=; a=(''$x b); echo ${#a[@]}",
  "declare -a x; declare -A z=(); readonly -a RA=(x); export U=3; local l=1",
  "set -- 'a b' '' 'c d'; IFS=:; printf '<%s>' \"$@\" \"$*\" \"p$@s\" $@ $*; echo",
  "cat <(echo hi); x=$(< nofile); echo $?",
  "echo 2 >&1; set -C; echo 3 >|f; { echo 1; nosuch; echo 2; } >/f 2>&1",
  "awk 'BEGIN { x=\"kept\"; print (\"no_such_cmd\" | getline x),x; print (\"true\" | getline x),x; print (\"\" | getline x),x }'",
  "awk 'BEGIN { print (1 ? \"kept\" : \"echo wrong > leak\" | getline x),x; print (0 ? \"skip\" : \"echo chosen\" | getline x),x }'",
  "awk 'BEGIN { print (1 ? \"echo left\" | getline v : \"echo right\" | getline v),v; print ((1 ? \"echo grouped\" : \"echo other\") | getline),$0 }'",
  "a=(x); declare a[9007199254740991]=edge; echo \"max:$?:${#a[@]}\"; declare a[9007199254740992]=over; echo \"over:$?:${#a[@]}:${a[9007199254740991]}\"; typeset a[9223372036854775807]=imax ok=1; echo \"imax:$?:${#a[@]}:$ok\"",
];

test("S8b residual site spans match shipped strictly", () => {
  const is = makeInst(shippedMod), ic = candMod ? makeInst(candMod) : null;
  for (const s of S8B_SITES) {
    const a = analyzeSites(is, lims, s, 100000);
    if (ic) assert.deepEqual(analyzeSites(ic, lims, s, 100000), a, s);
  }
});

if (candMod) test("S8b zero anaDiff, traceDiff and covDiff on full corpus", () => {
  const is = makeInst(shippedMod), ic = makeInst(candMod);
  const ns = is.engine.coverageFeatures(), nc = ic.engine.coverageFeatures();
  assert.deepEqual(nc, ns);
  let total = 0, execMatch = 0;
  for (const f of walkCases("test/cases")) {
    const c = JSON.parse(readFileSync(f, "utf8")), noFiles = !(c.files && Object.keys(c.files).length > 0);
    for (const s of c.steps ?? []) {
      if (typeof s.script !== "string") continue;
      total++;
      assert.deepEqual(analyzeSites(ic, lims, s.script, 100000), analyzeSites(is, lims, s.script, 100000), `ana:${f}:${s.script}`);
      if (noFiles && s.script.length <= 2048) {
        const es = runExec(is.engine, s.script), ec = runExec(ic.engine, s.script);
        if (!es.done || !ec.done || (ec.exit === 2 && ec.err === "sh2: unsupported\n")) continue;
        execMatch++;
        assert.deepEqual(ec.trace, es.trace, `trace:${f}:${s.script}`);
        const deferredErr = ec.exit === 2 && es.exit === 2 && es.out === "" && ec.err === es.err && ec.cov.length === 0
          && es.err.startsWith("bash: syntax error: Parse error at 1:1: syntax error near unexpected token ");
        if (!deferredErr) assert.deepEqual(ec.cov.map((i) => nc[i]), es.cov.map((i) => ns[i]), `cov:${f}:${s.script}`);
      }
    }
  }
  assert.ok(total >= 9000 && execMatch >= 3800, `total=${total} execMatch=${execMatch}`);
});

if (candMod) test("S8b strict zero site diffs on full S8a combinatorial sweep", () => {
  const is = makeInst(shippedMod), ic = makeInst(candMod), cases = [];
  for (const p of ["", "A=1 ", "TIMEFORMAT=x ", "> /scratch/a ", "! ", "time ", "time -p ", "A=1 time ", "A=1 ! ", "coproc ", "coproc J ", "coproc A=1 ", "coproc > /scratch/a "])
    for (const c of ["pwd", "time", "time pwd", "[[ a == a ]]", "[[", "]]", "coproc pwd", "coproc JOB { pwd; }", "if true; then pwd; fi", "select x in a; do pwd; done", "{ pwd; }", "( pwd )", "(( 1 ))", "}", "in"])
      cases.push(p + c, `if true; then ${p}${c}; fi`, `( ${p}${c} )`, `case y in b) ${p}${c};; esac`);
  for (const o of [";", "&", "|", "|&", "||", "&&", "\n"]) for (const t of ["", ";", "; pwd", "&", "& pwd", "| pwd", "|| pwd", "&& pwd", "\npwd", ")", "}", ";;", ";&", ";;&", "fi", "done", "esac", "else", "then", "do"])
    cases.push(`pwd ${o} ${t}`, `if true; then pwd ${o} ${t}`, `{ pwd ${o} ${t}`);
  for (const c of ["pwd", "cat /scratch/a", "echo"]) for (const o1 of [">", ">>", "<", "1>", "2>", "2&>", "2&>>", "{fd}>", "<<", "<<-", "<<<", "&>", "&>>"]) {
    cases.push(`${c} ${o1}`, `${c} ${o1};`, `${c} ${o1} && pwd`, `${c} ${o1} ""`, `${c} ${o1} <(echo hi)`, `${c} ${o1} >(cat)`);
    for (const o2 of [">", ">>", "<", "||", "&&", "|", ";", "&"]) cases.push(`${c} ${o1} ${o2} x`);
  }
  for (const h of ["<<EOF", "<<-EOF", "<<'EOF'"]) for (const b of ["$x", "$(echo s)", "`echo s`", "${x}", "$((1))", "b\\\nc", "$(echo s)\nb\\\nc", "${x}\nb\\\nc", "$((1))\nb\\\nc"]) cases.push(`cat ${h}\n${b}\n${h.includes("-") ? "\t" : ""}EOF`);
  for (const k of ["for", "select"]) for (const v of ["x", "x=1", "fi", "then", "in", "do", "done", "function", "time", "{", "{ ", "{x", "[[", "]]", "123", "$(x)"]) for (const b of ["do pwd; done", "do done", "pwd; done", "done"]) cases.push(`${k} ${v}; ${b}`, `${k} ${v}\n${b}`);
  for (const b of ["{ pwd; }", "{ }", "{ ; }"]) cases.push(`for ((i=0;i<2;i++)) ${b}`, `for ((i=0;i<2;i++)); ${b}`);
  for (const op of ["==", "=", "!=", "=~", "<", ">", "-eq"]) for (const rhs of ["a", "!(a)", "\"!(a)\"", "(b)", "^(x|y)+$", "^([a-z]+)=(v.*)$", "<", ">", ""]) cases.push(`[[ a ${op} ${rhs} ]]`, `A=1 [[ a ${op} ${rhs} ]]`, `coproc [[ a ${op} ${rhs} ]]`, `coproc J [[ a ${op} ${rhs} ]]`);
  for (const d of [62, 63, 64, 65, 66, 67, 68]) cases.push("(".repeat(d) + "pwd" + ")".repeat(d), "( ".repeat(d) + "pwd" + " )".repeat(d), "echo $(( " + "(".repeat(d) + "1" + ")".repeat(d) + " ))", "(( " + "(".repeat(d) + "1" + ")".repeat(d) + " ))", "[[ " + "( ".repeat(d) + "a" + " )".repeat(d) + " ]]");
  for (const s of new Set(cases)) assert.deepEqual(analyzeSites(ic, lims, s, 100000), analyzeSites(is, lims, s, 100000), s);
});

if (candMod) test("S8b coverage and trace fuel invariance on S8b shapes", () => {
  const is = makeInst(shippedMod), ic = makeInst(candMod);
  const ns = is.engine.coverageFeatures(), nc = ic.engine.coverageFeatures();
  for (const s of S8B_COV) {
    const base = runExec(is.engine, s);
    for (const fuel of FUELS) {
      const es = runExec(is.engine, s, fuel), ec = runExec(ic.engine, s, fuel);
      if (!ec.done || (ec.exit === 2 && ec.err === "sh2: unsupported\n")) continue;
      assert.equal(ec.exit, base.exit, `exit:${fuel}:${s}`);
      assert.equal(ec.out, base.out, `out:${fuel}:${s}`);
      assert.equal(ec.err, base.err, `err:${fuel}:${s}`);
      assert.deepEqual(ec.trace, es.trace, `trace:${fuel}:${s}`);
      assert.deepEqual(ec.cov.map((i) => nc[i]), es.cov.map((i) => ns[i]), `cov:${fuel}:${s}`);
    }
  }
});

if (candMod) test("S8b declare-family subscript sweep matches shipped strictly", () => {
  const is = makeInst(shippedMod), ic = makeInst(candMod);
  const ns = is.engine.coverageFeatures(), nc = ic.engine.coverageFeatures();
  const builtins = ["declare", "local", "typeset", "readonly", "export"];
  const opts = ["", "-a ", "-A ", "-i ", "-r ", "-x ", "-- ", "+a "];
  const ops = [
    "a[x]", "a[x]=val", "a[x]=\"val\"", "'a[x]=val'", "\"a[x]=val\"", "a[x]+=1",
    "a[$x]", "a[$x]=val", "a[$x]=\"val\"", "'a[$x]=val'", "\"a[$x]=val\"",
    "a[$(echo 0)]", "a[$(echo 0)]=val", "a[$(echo 0)]=\"val\"", "\"a[$(echo 0)]=val\"",
    "a[1+2]", "a[1+2]=val", "a[1+2]=\"val\"", "'a[1+2]=val'", "\"a[1+2]=val\"",
    "a[0]", "a[0]=zero", "a[0]=zero a[1]=one", "x=1 a[0]=zero", "a[0]=zero x=1",
    "a[0] a[1]=one", "x=1", "x=\"1\"", "'x=1'", "x=1 y=2", "a=(1 2)", "a[0]=", "x=",
  ];
  let checked = 0, admitted = 0;
  for (const b of builtins) for (const o of opts) for (const op of ops) {
    for (const s of [`${b} ${o}${op}`, `f() { ${b} ${o}${op}; }; f`]) {
      checked++;
      assert.deepEqual(analyzeSites(ic, lims, s, 100000), analyzeSites(is, lims, s, 100000), `ana:${s}`);
      const es = runExec(is.engine, s), ec = runExec(ic.engine, s);
      if (!es.done || !ec.done || (ec.exit === 2 && ec.err === "sh2: unsupported\n")) continue;
      admitted++;
      assert.equal(ec.exit, es.exit, `exit:${s}`);
      assert.equal(ec.out, es.out, `out:${s}`);
      assert.equal(ec.err, es.err, `err:${s}`);
      assert.deepEqual(ec.trace, es.trace, `trace:${s}`);
      assert.deepEqual(ec.cov.map((i) => nc[i]), es.cov.map((i) => ns[i]), `cov:${s}`);
    }
  }
  const fuelCases = [
    "declare a[0]=zero a[1]=one", "declare a[0]", "declare x=1 a[0]=zero", "declare -a a[0]=zero",
    "typeset a[0]=zero a[1]=one", "readonly -a a[0]", "export -a a[0]", "local a[0]=zero a[1]=one",
    "declare a[1+2]=val", "declare a[x]=val", "declare 'a[1+2]=val'", "declare -a a[0] a[1]=one x=2",
  ];
  for (const s of fuelCases) for (const fuel of FUELS) {
    const es = runExec(is.engine, s, fuel), ec = runExec(ic.engine, s, fuel);
    if (!ec.done || (ec.exit === 2 && ec.err === "sh2: unsupported\n")) continue;
    assert.deepEqual(ec.trace, es.trace, `trace:${fuel}:${s}`);
    assert.deepEqual(ec.cov.map((i) => nc[i]), es.cov.map((i) => ns[i]), `cov:${fuel}:${s}`);
  }
  assert.ok(checked > 2000 && admitted > 500, `checked=${checked} admitted=${admitted}`);
});

if (candMod) test("S8b declare-family option, trailing operand and raw-path parity", () => {
  const is = makeInst(shippedMod), ic = makeInst(candMod);
  const ns = is.engine.coverageFeatures(), nc = ic.engine.coverageFeatures();
  const check = (s, fuel = FUELS.at(-1)) => {
    assert.deepEqual(analyzeSites(ic, lims, s, 100000), analyzeSites(is, lims, s, 100000), `ana:${s}`);
    const es = runExec(is.engine, s, fuel), ec = runExec(ic.engine, s, fuel);
    if (!es.done || !ec.done || (ec.exit === 2 && ec.err === "sh2: unsupported\n")) return false;
    assert.equal(ec.exit, es.exit, `exit:${fuel}:${s}`);
    assert.equal(ec.out, es.out, `out:${fuel}:${s}`);
    assert.equal(ec.err, es.err, `err:${fuel}:${s}`);
    assert.deepEqual(ec.trace, es.trace, `trace:${fuel}:${s}`);
    assert.deepEqual(ec.cov.map((i) => nc[i]), es.cov.map((i) => ns[i]), `cov:${fuel}:${s}`);
    return true;
  };
  const repros = [
    "declare a[0] a[1]", "declare a b", "declare a[0] a[1] a[2]", "declare a b c",
    "declare x=1 y", "declare x=1 a[0]", "declare a[0]=z x", "declare x y",
    "declare x=1 y z", "declare x y=1 z", "declare -- a b", "declare +a a b",
    "declare -- a[0]=z a[1]", "declare +a a[0]=z a[1]",
    "declare -a", "declare -a -a", "declare -A -a", "declare -i -a", "declare -r -a", "declare -x -a", "declare +a -a",
    "declare -ax", "x=1; declare -a", "declare -a # c",
    "typeset -a", "typeset -a -a", "readonly -a", "readonly -a -a", "readonly +a -a", "readonly +f -a",
    "export -a", "export -a -a", "export +a -a", "export +f -a",
    "declare +f x=1", "declare +f x=1 y=2", "declare +f x=", "declare +f a=1 a[0]=2", "declare +f x=1 a[0]=zero",
    "declare +F x=1", "declare +F x=1 y=2", "declare +F x=", "declare +F a=1 a[0]=2", "declare +F x=1 a[0]=zero",
    "declare -p x=1", "declare -p x=1 y=2", "declare -p x=", "declare -p a=1 a[0]=2", "declare -p x=1 a[0]=zero",
    "typeset -p x=1", "typeset -p x=1 y=2", "typeset -p x=", "typeset -p a=1 a[0]=2", "typeset -p x=1 a[0]=zero",
    "readonly -p x=1", "readonly -p x=1 y=2", "readonly -p x=", "readonly -p a=1 a[0]=2", "readonly -p x=1 a[0]=zero",
    "export -p x=1", "export -p x=1 y=2", "export -p x=", "export -p a=1 a[0]=2", "export -p x=1 a[0]=zero",
    "declare -a -p x=1", "declare -r -p x=1", "declare -a +f x=1", "declare -i +f x=1+2",
    "declare +g x=1; echo \"g:$x\"", "declare +l x=1; echo \"l:$x\"",
    "declare +u x=1; echo \"u:$x\"", "declare +A x=1; echo \"A:$x\"",
    "declare -l x=ABC; declare +l x=DEF; echo \"rl:$x\"",
    "declare -u x=abc; declare +u x=def; echo \"ru:$x\"",
    "declare -A a=([k]=v); declare +A a=([k2]=w); echo \"rA:${a[k]} ${a[k2]}\"",
    "declare -l -u x=AbC; echo \"lu:$x\"", "declare -u -l x=AbC; echo \"ul:$x\"",
    "declare +a a=(1 2); echo \"pa:${a[0]}\"", "declare -a +a a=(1 2); echo \"apa:${a[0]}\"",
    "declare -p \"x=1\"", "declare -p 'x=1'", "declare -p x=\"1\"", "declare +f \"x=1\"", "declare +f 'x=1'",
    "declare -p -- x=1", "declare -p a[0]=1 x=2", "declare -a +g x=1; echo \"$?:$x\"",
    "declare -f; declare +f +F", "declare -pn ref=a", "declare -p -n ref=a",
  ];
  for (const s of repros) for (const fuel of FUELS) check(s, fuel);
  const letters = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
  let checked = 0, admitted = 0;
  for (const b of ["declare", "typeset", "local", "readonly", "export"]) {
    for (const sign of ["-", "+"]) for (const c of letters) {
      for (const op of ["", "x=1", "x=ABC", "x=1+2", "a=(1 2)", "a[0]=z", "a[0] a[1]", "x=1 y", "x y", "-a"]) {
        checked++;
        if (check(op ? `${b} ${sign}${c} ${op}` : `${b} ${sign}${c}`)) admitted++;
      }
    }
  }
  assert.ok(checked === 5200 && admitted > 3000, `checked=${checked} admitted=${admitted}`);
});
