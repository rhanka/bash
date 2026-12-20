// Differential S8a tests: analyzeSites, trace and coverage between shipped and candidate (--features bc2).
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { Instance } from "../host/core/instance.js";
import { analyzeSites } from "../host/core/analysis.js";
import { admitAgentScript } from "../host/core/agent.js";
import { dec, enc, internal } from "./kt.mjs";

const load = (p) => new WebAssembly.Module(readFileSync(p));
const shippedMod = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candMod = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const makeInst = (m) => { const i = new Instance(m, internal()); i.engine.configure(256n << 20n); return i; };
const lims = { maxLiveBytes: 64 << 20, maxHeredocSize: 16384 };

function walkCases(dir) {
  const out = [];
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const p = join(dir, e.name);
    if (e.isDirectory()) out.push(...walkCases(p));
    else if (e.name.endsWith(".case.json")) out.push(p);
  }
  return out.sort();
}
function runExec(engine, script, fuel = (1n << 64n) - 1n) {
  let fiber, shell, vfs;
  try {
    vfs = engine.Vfs.create(4_000_000n);
    shell = engine.Shell.create(vfs, {
      limits: { profile: "contain", overrides: [] }, grants: {},
      customCommands: [], env: [], defaultLayout: false, trace: true, coverage: true,
    });
    fiber = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false });
    let step = fiber.run(fuel);
    for (let i = 0; i < 5000 && step.tag !== "done"; i++) {
      if (step.tag === "out-of-fuel") { step = fiber.run(fuel); continue; }
      break;
    }
    if (step.tag !== "done") return { done: false };
    return {
      done: true, exit: step.val.exitCode, out: dec(fiber.takeStdout(65536)), err: dec(fiber.takeStderr(65536)),
      trace: fiber.takeTrace(1024), cov: Array.from(fiber.takeCoverage(4096)),
    };
  } catch { return { done: false }; } finally { for (const h of [fiber, shell, vfs]) try { h?.[Symbol.dispose](); } catch {} }
}

const LA1 = [
  "# é\n  printf '%s' \"a b\" '' | grep -n a", "pwd '", "é".repeat(8193), "", "if pwd; then cat 'a b'; else \"$C\" x; fi", "printf '%s' \"$(mcp_read 'x')\"",
  "(( $(pwd) + 1 ))", "[[ a =~ \"$(cat)\" ]]", "printf @($(pwd)|a)", "#" + "é".repeat(8191) + "x", "#" + "é".repeat(8192), "#" + "x".repeat(2048),
  "pwd > \"$(cat)\"", "p'rint'f \"%s\" '$(pwd); *'; pwd", "pwd() { cat; }; pwd", "eval pwd", "{ ".repeat(64) + "pwd;" + " };".repeat(64),
  "{ ".repeat(65) + "pwd;" + " };".repeat(65), "pwd;".repeat(128), "pwd;".repeat(129), "cat" + " x".repeat(63), "cat" + " x".repeat(64),
  `cat '${"é".repeat(512)}'`, `cat '${"é".repeat(512)}x'`, `pwd > '${"x".repeat(1024)}'`, `pwd > '${"x".repeat(1025)}'`, "(( a[\"$($C)\"] ))",
  "(( a[\"$($C)\"]=1 ))", "(( a[\"key\"] ))", "{ ".repeat(63) + "printf @(a); " + "}; ".repeat(63), "{ ".repeat(64) + "printf @(a); " + "}; ".repeat(64),
  "{ ".repeat(62) + "printf @(@(a)); " + "}; ".repeat(62), "{ ".repeat(63) + "printf @(@(a)); " + "}; ".repeat(63),
  "{ ".repeat(61) + "printf @(@(\"a\")); " + "}; ".repeat(61), "{ ".repeat(62) + "printf @(@(\"a\")); " + "}; ".repeat(62),
  "{ ".repeat(62) + "printf $(printf @(a)); " + "}; ".repeat(62), "{ ".repeat(63) + "printf $(printf @(a)); " + "}; ".repeat(63),
  "python3.12 -c pass", "timeout 1 pwd", "./script", "pwd; pwd() { echo x; }", "printf \"%s\" \"${x:-$(pwd)}\"", "cat <<< \"$(pwd)\"",
  "case x in \"$(pwd)\") pwd;; esac", "for x in \"$(pwd)\"; do pwd; done", "select x in \"$(pwd)\"; do pwd; done", "select x in \"$(pwd)\"; do pwd; done > out",
  "coproc cat <<< \"$(pwd)\"", "coproc JOB { cat <<< \"$(pwd)\"; }", "coproc JOB (cat <<< \"$(pwd)\")", "coproc JOB if true; then pwd; fi > out",
  "coproc JOB select x in \"$(pwd)\"; do pwd; done > out", "coproc JOB (( 1 + $(pwd) ))", "printf \"`pwd`\" \"`cat \\$X`\"",
  "A=($(pwd)); printf '%s' \"$(mcp_read 'x')\" '$(ignored)' \"${A:-$(ls)}\" > >(cat)", "printf x > '../scratch//a/../note'", "printf x > /scratch/dir/file",
  "printf x > /scratch-sibling/dir/file", "printf x 2> /scratch/a", "printf x >> /scratch/a", "printf x > /scratch/a > /scratch/b",
  "printf x > \"$target\"", "printf '%s' \"$VAR\"", "printf \"$FMT\" value", "! ! pwd", "printf $\"x\"",
  "(".repeat(66) + "pwd" + ")".repeat(66), "(".repeat(67) + "pwd" + ")".repeat(67),
  "( ".repeat(64) + "pwd" + " )".repeat(64), "( ".repeat(65) + "pwd" + " )".repeat(65),
  "echo $(( " + "(".repeat(63) + "1" + ")".repeat(63) + " ))", "echo $(( " + "(".repeat(64) + "1" + ")".repeat(64) + " ))",
  "(( " + "(".repeat(64) + "1" + ")".repeat(64) + " ))", "(( " + "(".repeat(65) + "1" + ")".repeat(65) + " ))",
  "[[ " + "( ".repeat(64) + "a" + " )".repeat(64) + " ]]", "[[ " + "( ".repeat(65) + "a" + " )".repeat(65) + " ]]",
];

const B1B2 = [
  "printf '%s' $HOME", "printf '%s' $1", "printf '%s' $@", "printf '%s' $*", "printf %s $HOME", "printf '%s' \"$1\"", "printf '%s' \"$@\"", "printf '%s' \"$*\"",
  "printf '%s' \"$HOME\"", "printf '%s' \"${HOME}\"", "printf '%s' ${HOME}", "printf '%s' *.rs", "printf '%s' ?", "printf '%s' [a-z]", "printf '%s' ~", "printf '%s' ~/x",
  "printf '%s' a{b,c}", "printf '%s' {1..3}", "printf '%s' {a b,c}", "printf '%s' {a} {b,c}", "printf '%s' @(a)", "printf '%s' +(a)", "printf '%s' *(a)", "printf '%s' ?(a)",
  "printf '%s' !(a)", "printf %s @()", "| pwd", "pwd |", "| cat /scratch/note", "| ls", "| grep -n x /scratch/note", "| printf '%s' hello", "cat /scratch/note |", "ls |",
  "printf '%s' hello |", "|", "| ", "|& pwd", "pwd |&", "pwd | | cat", "pwd | ; ls", "pwd |\n", "pwd |\ncat", "(pwd) |", "( | pwd )", "if true; then pwd |; fi",
  "if true; then | pwd; fi", "&& pwd", "|| pwd", "pwd &&", "pwd ||", "& pwd", "pwd &", "echo hi 4294967295> /scratch/a", "echo hi 4294967297> /scratch/a",
  "echo hi 18446744073709551616> /scratch/a", "echo hi 1> /scratch/a", "echo {x} y > /scratch/a", "echo !(a)", "echo !(a|b)", "ls !(*.rs)", "echo !(a)b", "echo a!(b)",
  "echo ! (a)", "!(a)", "! (a)", "echo (a)", "[[ $a $b ]]", "[[ a b ]]", "[[ a == !(b) ]]", "[[ a =~ !(b) ]]", "[[ !(a) ]]", "[[ -n == b ]]", "[[ a < b ]]", "[[ ( a ) ]]", "[[ \"!\" == ! ]]",
  "[[ a < !(a) ]]", "[[ a -eq !(a) ]]", "[[ -n !(a) ]]", "[[ !(a) == a ]]", "echo )", "echo x )", ")", "(echo x))", "if true; then ); fi", "{ ); }", "pwd > > x", "pwd 1> > /scratch/a",
  "echo > > x", "cat < < x", "echo 1> || pwd", "echo 1> ; pwd", "pwd &> /scratch/a", "if true; then if true; then pwd; fi; fi", "if true; then { pwd; }; fi", "if true; then ( pwd ); fi",
  "if true; then > /scratch/a; fi", "time -p; echo a", "((echo a) && (echo b))", "[[ ( a ) == b ]]", "[[ ( a )", "[[ > x", "[[ ; cat ]]", "! | pwd", "time | pwd", "time -p | pwd",
  "while echo a; echo b; done", "while echo a; do done", "until echo a; do done", "for x in a b; echo $x; done", "for x in a b; do done", "for x in a b do pwd; done",
  "for ((i=0; i<2; i++; i++)); do echo $i; done", "for ((i=0;i<2;i++)) { }", "for ((i=0;i<2;i++)) { pwd; }", "select x in a b; echo $x; done", "select x in a b; do done", "for x=1; do pwd; done", "for fi; do pwd; done",
  "A=1 time pwd", "TIMEFORMAT=x time pwd", "A=1 [[ a == a ]]", "A=1 coproc pwd", "coproc ! pwd", "coproc time pwd", "coproc [[ a == a ]]", "coproc coproc pwd", "coproc > /scratch/a",
  "pwd || ; pwd", "pwd && ; pwd", "pwd || & pwd", "pwd | & pwd", "for {; do pwd; done", "for [[; do pwd; done", "for ]]; do pwd; done", "[[ a =~ ^(x|y)+$ ]]", "[[ > ]]", "[[ < ]]",
  "cat <<EOF\n$(echo s)\nb\\\nc\nEOF", "cat <(echo hi)", "pwd >(cat)", "pwd 2&> /scratch/a", "pwd 2&>> /scratch/a", "echo ${ x}", "echo ${%}", "echo ${!a[*]}", "echo $((08))", "echo $((1 + ))", "echo $((1[2]))",
];
const FUELS = [1n, 7n, 4096n, (1n << 64n) - 1n];
const admKey = (r) => { const v = admitAgentScript(r, () => true); return typeof v === "string" ? v : [...v].sort(); };
const vEq = (a, b) => a.complete === b.complete && a.reason === b.reason && a.pilotSyntax === b.pilotSyntax && JSON.stringify(admKey(a)) === JSON.stringify(admKey(b));

test("S8a analyzeSites matches shipped on LA1 cases and limits", () => {
  const is = makeInst(shippedMod), ic = candMod ? makeInst(candMod) : null;
  for (const s of LA1) { const a = analyzeSites(is, lims, s, 100000); if (ic) assert.deepEqual(analyzeSites(ic, lims, s, 100000), a, s); }
  for (const [lim, ok] of [[1, false], [2, true]]) assert.equal(analyzeSites(ic ?? is, { maxLiveBytes: 64 << 20, maxHeredocSize: lim }, "cat <<EOF\nx\nEOF\n", 100000).complete, ok);
  assert.equal(analyzeSites(ic ?? is, lims, "#" + "x".repeat(2048), 1).reason, "limit");
});

test("S8a B1/B2 pilot gate, syntax parity and fuel invariance", () => {
  const is = makeInst(shippedMod), ic = candMod ? makeInst(candMod) : null;
  for (const s of B1B2) {
    const a = analyzeSites(is, lims, s, 100000);
    if (ic) { const b = analyzeSites(ic, lims, s, 100000); assert.deepEqual(b, a, s); assert.deepEqual(admKey(b), admKey(a), `admit:${s}`); }
    const base = runExec(is.engine, s, FUELS.at(-1));
    for (const fuel of FUELS) {
      assert.deepEqual(runExec(is.engine, s, fuel), base, `ship:${fuel}:${s}`);
      if (ic) { const ec = runExec(ic.engine, s, fuel); if (ec.done && !(ec.exit === 2 && ec.err === "sh2: unsupported\n")) { assert.equal(ec.exit, base.exit, `exit:${fuel}:${s}`); assert.equal(ec.out, base.out, `out:${fuel}:${s}`); assert.equal(ec.err, base.err, `err:${fuel}:${s}`); } }
    }
  }
});

if (candMod) test("S8a full corpus analyzeSites, trace and coverage comparison", () => {
  const is = makeInst(shippedMod), ic = makeInst(candMod), ns = is.engine.coverageFeatures(), nc = ic.engine.coverageFeatures();
  let total = 0, anaDiff = 0, vDiff = 0, pilotFT = 0, admFT = 0, compFT = 0, traceDiff = 0, covDiff = 0, execMatch = 0;
  for (const f of walkCases("test/cases")) {
    const c = JSON.parse(readFileSync(f, "utf8")), noFiles = !(c.files && Object.keys(c.files).length > 0);
    for (const s of c.steps ?? []) {
      if (typeof s.script !== "string") continue;
      total++;
      const a = analyzeSites(is, lims, s.script, 100000), b = analyzeSites(ic, lims, s.script, 100000);
      if (JSON.stringify(a) !== JSON.stringify(b)) {
        anaDiff++; if (!vEq(a, b)) vDiff++; if (!a.pilotSyntax && b.pilotSyntax) pilotFT++; if (!a.complete && b.complete) compFT++;
        if (typeof admitAgentScript(a, () => true) === "string" && typeof admitAgentScript(b, () => true) !== "string") admFT++;
      }
      if (noFiles && s.script.length <= 2048) {
        const es = runExec(is.engine, s.script), ec = runExec(ic.engine, s.script);
        if (!es.done || !ec.done || (ec.exit === 2 && ec.err === "sh2: unsupported\n") || es.exit !== ec.exit || es.out !== ec.out || es.err !== ec.err) continue;
        execMatch++;
        if (JSON.stringify(es.trace) !== JSON.stringify(ec.trace)) traceDiff++;
        if (JSON.stringify(es.cov.map((i) => ns[i])) !== JSON.stringify(ec.cov.map((i) => nc[i]))) covDiff++;
      }
    }
  }
  assert.equal(vDiff, 0); assert.equal(pilotFT, 0); assert.equal(admFT, 0); assert.equal(compFT, 0); assert.equal(traceDiff, 0);
  assert.ok(total >= 9000 && execMatch >= 3800); assert.ok(anaDiff <= 19, `anaDiff=${anaDiff}`); assert.ok(covDiff <= 70, `covDiff=${covDiff}`);
});
if (candMod) test("S8a exhaustive prefix, op, redirect, heredoc, loop, cond and depth sweep", () => {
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
  for (const x of ["[[ > ]]", "[[ < ]]", "[[ -n < b ]]", "[[ -n ( ]]", "[[ ; ]] ]]", "echo ${ x}", "echo ${%}", "echo ${!a[*]}", "echo ${!a[0]}", "echo $((08))", "echo $((1 + ))", "echo $((1[2]))", "cat <<EOF <(cat)\nhi\nEOF", "a=b() { pwd; }", "f() ()", "pwd ) ; pwd", "ls []", "[ []"]) cases.push(x);
  for (const c of ["echo", "printf '%s'", "cat", "pwd", "ls", ":"])
    for (const w of ["a[x]", "a[$x]", "a[$x]=x", "a[$(pwd)]", "a[$(pwd)]=x", "a[`pwd`]", "a[${x}]", "a[1+2]", "a[1 + 2]", "a[1 + 2]=x", "a[1 + 2]+=x", "a[ 1]=x", "a[1 ]=x", "a[a b]=x", "a[1;2]=x", "a[a>b]=x", "a[a(b)]=x", "a['$x']", 'a["$x"]', "a[\\$x]", "a['$(pwd)']=x", 'a["$(pwd)"]=x', "a[x\\]", "a[!]x", "a[^]x", "a[[:]=x", "a[a'b]=x", 'a[a"b]=x', "a[x][y]=x", "a[x]*", "a[$x]*", "*a[1 + 2]=x", "'a[1 + 2]=x'", '"a[1 + 2]=x"', "'a[$x]'", '"a[$x]"', "a[1 + 2]+=(1 2)", "a[$(echo a b)]=x", "a[']x']=v", "a{b,c[x]}", "a{b,c[$x]}"])
      cases.push(`${c} ${w}`, `${c} ${w}; pwd`);
  for (const x of ["[[ a =~ a[$x] ]]", "[[ a =~ a[$(pwd)] ]]", "[[ a =~ a[1 + 2]=v ]]", "[[ a =~ a[$x]=1 ]]", "echo $(( a[$x] ))", "echo $(( a[$(pwd)] ))", "echo $(( a[${x}] ))", "echo $(( a[0][1] ))", "echo $(( a[08] ))", "echo $(( a[1+] ))", "echo $(( 0b1 ))", "echo $(( 0a ))", "echo $(( 1 ? 2 ))", "echo $(( 1 2 ))", "echo ${x:-a[$y]}", "echo ${x:-a[$(pwd)]}", "echo ${x@}", "echo ${x@P}", "echo ${x@Q}", "echo ${!x@}", "echo ${@}", "echo @(a", "echo a@(b", "f() { pwd; }", "f() ( pwd )", "f() (( 1 ))", "f() [[ a == a ]]", "A=1 f() { pwd; }", "A=1 for ((i=0;i<2;i++)); do pwd; done", "case in esac", "function f(a) { pwd; }", "cat <<EOF; pwd\nhi\nEOF", "if true; then echo hi << x; fi", "echo << a[$x]", "echo > a[x]+=(1)", "for i in a[x]+=(1); do pwd; done", "for i in a > /scratch/a; do pwd; done", "{}<(echo a)", "{}>(cat)", "} [[", "a[x]A[0]=1", "a[\\]x]=1", "cat <<EOF\n${a[x]}\n\tEOF"]) cases.push(x);
  for (const s of cases) { const a = analyzeSites(is, lims, s, 100000), b = analyzeSites(ic, lims, s, 100000); assert.ok(vEq(a, b), `${s}\nS:${JSON.stringify(a)}\nC:${JSON.stringify(b)}`); }
});
