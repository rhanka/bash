// Differential SH8e tests: report parity and bounded linear time/work for bc2::sites
// on adversarial inputs up to 14 KB (braces, brackets, POSIX classes, heredocs, arithmetic).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { instantiate } from "../dist/js/kernel/kernel.js";
import { Instance } from "../host/core/instance.js";
import { analyzeSites } from "../host/core/analysis.js";
import { admitAgentScript } from "../host/core/agent.js";

const load = (p) => new WebAssembly.Module(readFileSync(p));
const shippedMod = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candMod = process.env.SZBC2_CORE ? load(process.env.SZBC2_CORE) : null;
const makeInst = (m) => {
  const i = new Instance(m, { kernel: { instantiate, module: m } });
  i.engine.configure(256n << 20n);
  return i;
};
const lims = { maxLiveBytes: 64 << 20, maxHeredocSize: 16384 };

const BRACE_EDGES = ["echo {a,b}", "echo {a}", "echo {1..3}", "echo {a..z..2}", "echo {{a,b}", "echo {a,{b,c}}", "echo \"{a,b}\"", "echo '{a,b}'", "echo {a{b,c}d}", "echo ,{a,b}", "echo {{x}} {a..}", "echo ${x:-[a\\]b}", "[[ a =~ [[:digit:]] ]]", "[[ a =~ [a]b[c] ]]", "[[ a =~ [[: ]]", "cat <<EOF\n\\a\\b\\c\\$(echo x)\nEOF\n"];
const NESTED_BAD_SUBST = ["echo ${x:-${${a}}}", "echo ${x:=${${a}}}", "echo ${x:?${${a}}}", "echo ${x:+${${a}}}", "echo ${x#${${a}}}", "echo ${x%${${a}}}", "echo ${x^${${a}}}", "echo \"${x:-${${a}}}\"", "${x:-${${a}}} pwd", "mcp_read ${x:-${${a}}}", "echo ${x:-${${a}}}; mcp_read x", "echo ${x:-foo${${a}}bar}", "echo ${x:-${y:-${${a}}}}", "echo ${x:-${a[0]}}", "echo ${x/${${a}}/b}", "echo ${x/a/${${b}}}", "echo ${x/a/b}", "echo ${${a}}", "echo ${x:-${a.b}}", "echo ${x:-${1a}}", "echo ${x:-${$a}}", "echo ${x:-${{a}}}", "echo ${x:-${x@P}}", "echo ${x:-${x@Q}}", "echo ${x:-${x@Qextra}}", "echo ${x:-${#x:1}}", "echo ${x:-${#${a}}}", "echo ${x:-${!${a}}}", "echo ${x:-${!arr[@]}}", "echo ${x:-${!pfx*}}", "echo ${x:-${!arr[0]}}", "echo ${x:-${!#a}}", "echo ${x:-${!!a}}", "echo ${${a}:-$(mcp_read x)}", "echo ${x:1:${${a}}}", "echo ${x:-a}${${b}}", "cat <<EOF\n${x:-${${a}}}\nEOF\n"];
const LINEAR_PROBES = [
  ["brace_open", "echo ", "{", ""], ["brace_comma", "echo ,", "{", "}"], ["brace_empty_close", "echo ", "{", "}"], ["brace_nested_ok", "echo ", "{", "{a,b}"], ["brace_dots_nested", "echo ", "{a..", "}"],
  ["word_bracket", "echo ", "[", ""], ["word_posix", "echo ", "[[:", ""], ["regex_bracket", "[[ a =~ ", "[", " ]]"], ["regex_posix", "[[ a =~ ", "[[:", " ]]"], ["regex_bslash_rb", "[[ a =~ ", "[", "\\] ]]"],
  ["regex_open_close", "[[ a =~ ", "[", "a] ]]"], ["regex_posix_close", "[[ a =~ ", "[[:", "] ]]"], ["param_bracket", "echo ${x:-", "[", "}"], ["param_posix", "echo ${x:-", "[[:", "}"], ["param_bslash_rb", "echo ${x:-", "[", "\\]}"],
  ["param_open_close", "echo ${x:-", "[", "a]}"], ["param_open_opq_close", "echo ${x:-", "[", "$a]}"], ["param_posix_close", "echo ${x:-", "[[:", "]}"], ["dparen_open", "(( ", "(( ", ""], ["heredoc_body", "cat <<EOF\n", "a", "\nEOF\n"],
  ["heredoc_bslash", "cat <<EOF\n", "\\a", "\nEOF\n"], ["sq_long", "echo '", "a", "'"], ["dq_var", "echo \"$", "a", "\""], ["param_op", "${x:-", "a", "}"], ["arith_num", "(( ", "9", " ))"], ["arith_base", "(( 16#", "f", " ))"],
];

test("SH8e brace/bracket/heredoc edge rows match shipped report", () => {
  const is = makeInst(shippedMod);
  const ic = candMod ? makeInst(candMod) : null;
  for (const s of BRACE_EDGES) {
    const rs = analyzeSites(is, lims, s, 100_000);
    if (ic) assert.deepEqual(analyzeSites(ic, lims, s, 100_000), rs, s);
  }
});

test("SH8e nested/invalid parameter expansions match shipped report", () => {
  const is = makeInst(shippedMod);
  const ic = candMod ? makeInst(candMod) : null;
  for (const s of NESTED_BAD_SUBST) {
    const rs = analyzeSites(is, lims, s, 100_000);
    if (ic) assert.deepEqual(analyzeSites(ic, lims, s, 100_000), rs, s);
  }
});

if (candMod) test("SH8e adversarial 14 KB inputs stay fast and bounded linear", () => {
  const is = makeInst(shippedMod);
  const ic = makeInst(candMod);
  for (const [label, pre, unit, suf] of LINEAR_PROBES) {
    const reps = Math.floor((14_000 - pre.length - suf.length) / unit.length);
    const s = pre + unit.repeat(reps) + suf;
    const ms = { work: 0 }, mc = { work: 0 };
    const rs = analyzeSites(is, lims, s, 100_000, ms);
    const t0 = performance.now();
    const rc = analyzeSites(ic, lims, s, 100_000, mc);
    const dt = performance.now() - t0;
    assert.notEqual(rc, undefined, `exhausted:${label}: work=${mc.work}`);
    assert.deepEqual(rc, rs, `report:${label}`);
    assert.ok(dt < 100, `slow:${label}: ${dt.toFixed(1)}ms`);
    assert.ok(mc.work > 0 && mc.work <= Math.max(ms.work, 2000), `work:${label}: ${mc.work} vs ${ms.work}`);
    if (label.includes("bslash_rb") || label.includes("open_close") || label.includes("posix_close")) {
      const m1 = { work: 0 }, m4 = { work: 0 };
      const r1 = analyzeSites(ic, lims, pre + unit.repeat(1024) + suf, 100_000, m1);
      const r4 = analyzeSites(ic, lims, pre + unit.repeat(4000) + suf, 100_000, m4);
      assert.notEqual(r1, undefined, `exhausted1k:${label}`);
      assert.notEqual(r4, undefined, `exhausted4k:${label}`);
      assert.ok(m4.work <= m1.work * 4.5, `quadratic:${label}: 1k=${m1.work} 4k=${m4.work}`);
    }
  }
});

const R2_FINDINGS = [
  ["F1 pipe keyword", ["pwd | ! pwd", "echo } | ! pwd", "pwd | !", "pwd |& ! pwd", "echo hi | time pwd", "pwd | time pwd", "pwd | time -p pwd", "pwd |& time pwd"]],
  ["F2 heredoc then [[ or ((", ["cat <<EOF\nhi\nEOF\n [[ a == b ]]", "cat <<EOF\nhi\nEOF\n{ pwd; } [[ a == b ]]", "{ pwd; } [[ a == b ]]", "cat <<EOF\nhi\nEOF\n(( 1 ))"]],
  ["F3 array nested parens", ["a=((1))", "a=(((1)))", "a=( (1) )", "a=(1 (2) 3)", "a+=((1))", "a[0]=((1))", "a=((1)"]],
  ["F4 case nested parens", ["case x in ((a))) ;; esac", "case x in a|(b)) ;; esac", "case x in ((a|b))) ;; esac", "case x in a) (( 1 )) ;; esac"]],
  ["F5 unclosed extglob", ["*(", "*(printf", "?(}~done]]", "xin\"\"]]?(", "echo *(printf", "echo *(printf && ?(}~done]]", "?(a\n@(a\nforthen"]],
  ["F6 param/dq/array depth cap", ["echo " + "${".repeat(64) + "a" + "}".repeat(64), "echo " + "${".repeat(65) + "a" + "}".repeat(65), "echo \"" + "${".repeat(64) + "a" + "}".repeat(64) + "\"", "echo ${x:-" + "${".repeat(64) + "a" + "}".repeat(64) + "}", "echo $(" + "${".repeat(64) + "a" + "}".repeat(64) + ")", "echo ${x:-" + "{".repeat(64) + "}".repeat(64) + "}", "a=" + "(".repeat(65) + "1" + ")".repeat(65)]],
  ["Note 7 unclosed POSIX bracket", ["echo ${x:-[[:$a]}", "echo ${x:-[[.$a]}", "echo ${x:-[[=$a]}", "echo ${x:-[[:digit:]$a]}", "[[ a =~ [[:$a] ]]", "[[ a =~ [[:digit:]][b$c] ]]"]],
  ["R3 F1 array adjacent word", ["a=(1 2)pwd", "a=(1 2)$(pwd)", "arr=(x y)mcp_read k", "a=(1 2)echo", "a=(1 2)echo hi", "a=(1 2)time pwd", "a=(1 2){ pwd; }", "a=(1 2)[[ a == b ]]", "a=(1 2)cat f", "a=(1 2)ls", "a=(1 2)$x", "a=(1 2){a,b}", "a=(1 2)*", "a=(1 2)[a]", "a=()pwd", "a=(1)pwd", "a=(1 2)`pwd`", "a=(1 2)a=(3 4)pwd", "a=(1|2)pwd", "a[0]=(1 2)pwd", "a[0]=(1 2)$(pwd)", "a=(1 2)\\)", "a=(1 \"2)\" 3)pwd", "a=($(echo x))pwd", "a=(1 2)$((1+2))", "a=(" + "1 ".repeat(600) + ")pwd"]],
  ["R3 F2 pipe redir-only stage", ["pwd | 2>&1 | cat", "pwd | 2>&1 |", "pwd | > /scratch/x | cat", "echo hi | 2>&1 | cat", "pwd | &> x | cat", "pwd | 2>&1 | 3>&2 |", "pwd |& 2>&1 | cat", "pwd | {fd}>x | cat", "pwd | >(cat) | cat", "pwd | 2>&1\n! pwd", "pwd | 2>&1\ntime pwd"]],
  ["R3 F3 argv64 error precedence", ["echo " + "a ".repeat(64) + "`", "echo " + "a ".repeat(64) + "'", "echo " + "a ".repeat(64) + "\"", "echo " + "a ".repeat(64) + "$(", "echo " + "a ".repeat(64) + "${", "echo " + "a ".repeat(64) + "$((", "echo " + "a ".repeat(64) + "a=(1", "echo " + "a ".repeat(64) + "| |", "echo " + "a ".repeat(64)]],
  ["R4 F1 unclosed extglob brace", ["mcp_read +({a,b}", "mcp_read @({a,b}", "cat +({a,b}", "ls +({a,b}", "mcp_read +({a,b} ", "mcp_read +({a,b}x", "mcp_read +({a,b}; pwd", "mcp_read +({a,b}\npwd", "mcp_read +({a..z}", "mcp_read +($x", "mcp_read +([a]", "mcp_read +(*", "mcp_read +(@(a)", "mcp_read +(\"${x}\"", "mcp_read +('a)b'", "mcp_read +(\"a)b\"", "mcp_read \\@(", "mcp_read \\+(a", "mcp_read \\+(a) b"]],
  ["R4 F2 unclosed extglob subst", ["cat @( ||`", "mcp_read @( ||`", "mcp_read ls!( `", "mcp_read +({a,b} `", "mcp_read +({a,b}$(", "mcp_read +({a,b}'", "mcp_read +({a,b}\"", "mcp_read +({a,b}${", "mcp_read +(a\\n`", "mcp_read +(\"a)b\"`", "mcp_read +('a)b'`", "mcp_read +('a)b", "mcp_read +(\"a)b"]],
];

for (const [label, rows] of R2_FINDINGS) {
  test(`SH8e ${/^R[34] /.test(label) ? label : `R2 ${label}`} matches shipped report`, () => {
    const is = makeInst(shippedMod);
    const ic = candMod ? makeInst(candMod) : null;
    for (const s of rows) {
      const rs = analyzeSites(is, lims, s, 100_000);
      if (ic) assert.deepEqual(analyzeSites(ic, lims, s, 100_000), rs, s);
    }
  });
}

if (candMod) test("SH8e R4 differential guard: zero admission flips on fuzz seeds and pilot extglobs", () => {
  const is = makeInst(shippedMod), ic = makeInst(candMod);
  const adm = (r) => { const a = admitAgentScript(r, () => true); return a instanceof Set ? [...a].sort().join(",") : a; };
  const lcg = (s) => () => ((s = (Math.imul(s, 1664525) + 1013904223) >>> 0) / 0x100000000);
  const FRAGS = ["mcp_read ", "cat ", "ls ", "pwd", "echo ", "printf ", "grep ", "a=", "a=(1 2)", "a[0]=(1)", "+(", "@(", "*(", "?(", "!(", "{a,b}", "{1..3}", "{a}", "`", "'", "\"", "$(", "${", "$((", ")", "(", "((", "))", "[[", "]]", ";", "&&", "||", "|", "|&", "\n", " ", "\\", "\\)", "function ", "time ", "! ", "if ", "then ", "fi", "case ", "in ", "esac", "2>&1", ">/scratch/a", "x", "$x", "[a]", "[[:digit:]]", "#", "a|b"];
  for (const seed of [0x383d04, 0x383d05]) {
    const rnd = lcg(seed);
    for (let i = 0; i < 4000; i++) {
      let s = ""; for (let j = 0, n = 1 + Math.floor(rnd() * 6); j < n; j++) s += FRAGS[Math.floor(rnd() * FRAGS.length)];
      assert.equal(adm(analyzeSites(ic, lims, s, 100_000)), adm(analyzeSites(is, lims, s, 100_000)), `flip(${seed.toString(16)}):${JSON.stringify(s)}`);
    }
  }
  const B = ["{a,b}", "{a}", "{1..3}", " ||`", "`", "$(", "'", "\"", "${", "{a,b} `", "{a,b}$(", "{a,b}'", "{a,b}; pwd", "{a,b}\npwd", "a\\)b", "a\\)b`", "\"a)b\"`", "'a)b'`", "a$x", "a[0]", "@(a)"];
  for (const p of ["mcp_read", "cat", "ls", "pwd", "grep -n x", "printf '%s'"]) for (const o of ["+(", "@(", "*(", "?(", "ls!(", "\\+("]) for (const b of B) {
    const s = `${p} ${o}${b}`;
    assert.equal(adm(analyzeSites(ic, lims, s, 100_000)), adm(analyzeSites(is, lims, s, 100_000)), `flipC:${JSON.stringify(s)}`);
  }
});
