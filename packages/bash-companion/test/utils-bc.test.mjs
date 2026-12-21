import { test } from "node:test";
import assert from "node:assert/strict";
import { makeBash } from "./helpers.mjs";

const bcRun = async (b, expr, args = "") => b.exec(`printf %s '${expr.replaceAll("'", "'\\''")}' | bc ${args}`);

test("bc evaluates arithmetic, scale, precedence, and wraps lines at 70 columns", async () => {
  const b = makeBash();
  assert.equal((await bcRun(b, "2+3*4\n-2^2\n-3^2\n3*-2^2\n(-2)^2\n-(2^2)\n0^0\n")).stdout, "14\n4\n9\n12\n4\n-4\n1\n");
  assert.equal((await bcRun(b, "1-2^2\n2^3^2\nscale=4; -2^-2\n")).stdout, "-3\n512\n.2500\n");
  const wexp = await bcRun(b, "-2^0.5\n");
  assert.equal(wexp.stdout, "1\n"); assert.equal(wexp.exitCode, 0);
  assert.match(wexp.stderr, /Runtime warning \(func=\(main\), adr=\d+\): non-zero scale in exponent\n/);
  assert.equal((await bcRun(b, "scale=10; 1/3; 0/1; sqrt(2)\n")).stdout, ".3333333333\n0\n1.4142135623\n");
  assert.equal((await bcRun(b, "scale=4; 5%3; 5.5%2; 2^-3; (-2)^-3\n")).stdout, ".0002\n0\n.1250\n-.1250\n");
  assert.equal((await bcRun(b, "length(0); length(0.00); length(0.05); length(-12.34); scale(1.200); scale(100)\n")).stdout, "1\n2\n2\n4\n3\n0\n");
  const w67 = (await bcRun(b, "10^67\n")).stdout;
  const w68 = (await bcRun(b, "10^68\n")).stdout;
  assert.equal(w67.length, 69);
  assert.equal(w68, `${"1" + "0".repeat(67)}\\\n0\n`);
  assert.equal(
    (await bcRun(b, "2^250\n")).stdout,
    "18092513943330655534932966407607485602073435104006338131165247501236\\\n42650624\n",
  );
});

test("bc handles ibase, obase, last, print, comments, and quit", async () => {
  const b = makeBash();
  assert.equal((await bcRun(b, "ibase=16; FF; obase=16; 255\n")).stdout, "255\n 01 05 03\n");
  assert.equal((await bcRun(b, "ibase=16; obase=10; FF; 10\n")).stdout, "FF\n10\n");
  assert.equal((await bcRun(b, "ibase=16; F; G\n")).stdout, "15\n16\n");
  assert.equal((await bcRun(b, "ibase=17\n10\n1F\nFF\n")).stdout, "17\n32\n270\n");
  assert.equal((await bcRun(b, "ibase=36\nZ\n10\nZZ\n")).stdout, "35\n36\n1295\n");
  const bw = await bcRun(b, "ibase=100\n10\nibase=0\nibase=-5\nobase=1\nobase=-5\nscale=-1\n");
  assert.equal(bw.exitCode, 0); assert.equal(bw.stdout, "36\n");
  assert.match(bw.stderr, /ibase too large, set to 36\n.*ibase too small, set to 2\n.*negative ibase, set to 2\n.*obase too small, set to 2\n.*negative obase, set to 2\n.*negative scale, set to 0\n/s);
  assert.equal((await bcRun(b, "obase=100; 12345\n")).stdout, " 01 23 45\n");
  assert.equal((await bcRun(b, "scale=4; obase=16; 1/2\n")).stdout, ".8000\n");
  assert.equal((await bcRun(b, "scale=4; a=1/3; a; (x=5); x=6; last; .\n")).stdout, ".3333\n5\n5\n5\n");
  assert.equal((await bcRun(b, '/* multi\nline */ # hash\nprint "hi", 1+2, "\\n"\n')).stdout, "hi3\n");
  assert.equal((await bcRun(b, "1; quit; 2\n")).stdout, "1\n");
  assert.equal((await bcRun(b, "x=5; x++\n")).stdout, "5\n");
});

test("bc supports control flow, define, auto, return, recursion, and arrays", async () => {
  const b = makeBash();
  const prog = [
    "define f(n) { auto r; if (n<=1) return 1; r = n * f(n-1); return r }",
    "f(20)",
    "s=0; for (i=1; i<=10; i++) s+=i; s",
    "i=0; while (i<5) { i++; if (i==3) continue; if (i==4) break }",
    "i",
    "a[0]=3; a[1]=4; a[0]*a[0]+a[1]*a[1]",
    "define g(x) { auto y; y=x+1; return y }",
    "y=99; g(5); y",
    "",
  ].join("\n");
  assert.equal((await bcRun(b, prog)).stdout, "2432902008176640000\n55\n0\n1\n2\n3\n4\n25\n6\n99\n");
});

test("bc -l math library matches GNU bc 1.07.1 to 20 decimal places", async () => {
  const b = makeBash();
  const expr = "s(0); s(1); c(0); c(1); a(0); a(1); l(1); l(2); l(10); e(0); e(1); e(2); e(10); j(0,0); j(0,1); j(1,0); j(1,1); j(2,3)\n";
  const expected = [
    "0",
    ".84147098480789650665",
    "1.00000000000000000000",
    ".54030230586813971740",
    "0",
    ".78539816339744830961",
    "0",
    ".69314718055994530941",
    "2.30258509299404568401",
    "1.00000000000000000000",
    "2.71828182845904523536",
    "7.38905609893065022723",
    "22026.46579480671651695790",
    "1.00000000000000000000",
    ".76519768655796655144",
    "0",
    ".44005058574493351595",
    ".48609126058589107690",
    "",
  ].join("\n");
  assert.equal((await bcRun(b, expr, "-l")).stdout, expected);
  assert.equal((await bcRun(b, "ibase=16; s(1)\n", "-l")).stdout, ".84147098480789650665\n");
});

test("bc reads files and reports errors and loop limits cleanly", async () => {
  const b = makeBash({ files: { "calc.bc": "a=6\na*7\n", "stop.bc": "1\nquit\n" } });
  assert.equal((await b.exec("bc calc.bc")).stdout, "42\n");
  assert.equal((await bcRun(b, "2\n", "stop.bc")).stdout, "1\n");
  assert.equal((await b.exec("bc missing.bc")).exitCode, 1);
  assert.equal((await b.exec("bc -Z")).exitCode, 1);
  const div0 = await bcRun(b, "1/0\n2\n");
  assert.equal(div0.exitCode, 0); assert.equal(div0.stdout, "2\n"); assert.match(div0.stderr, /Runtime error \(func=\(main\), adr=\d+\): Divide by zero\n/);
  const mod0 = await bcRun(b, "1%0\n2\n");
  assert.equal(mod0.exitCode, 0); assert.equal(mod0.stdout, "2\n"); assert.match(mod0.stderr, /Modulo by zero\n/);
  const p0 = await bcRun(b, "0^-1\n2\n");
  assert.equal(p0.exitCode, 0); assert.equal(p0.stdout, "2\n"); assert.match(p0.stderr, /divide by zero\n/);
  const sqn = await bcRun(b, "sqrt(-1)\n2\n");
  assert.equal(sqn.exitCode, 0); assert.equal(sqn.stdout, "2\n"); assert.match(sqn.stderr, /Square root of a negative number\n/);
  const nf = await bcRun(b, "nope(1)\n2\n");
  assert.equal(nf.exitCode, 0); assert.equal(nf.stdout, "2\n"); assert.match(nf.stderr, /Function nope not defined\.\n/);
  const pm = await bcRun(b, "define f(a){return a}\nf(1,2)\n2\n");
  assert.equal(pm.exitCode, 0); assert.equal(pm.stdout, "2\n"); assert.match(pm.stderr, /Parameter number mismatch\n/);
  const se = await bcRun(b, "--5\n++5\n5=3\n2\n");
  assert.equal(se.exitCode, 0); assert.equal(se.stdout, "2\n");
  assert.equal(se.stderr, "(standard_in) 1: syntax error\n(standard_in) 2: syntax error\n(standard_in) 3: syntax error\n");
  const oc = await bcRun(b, "1+2\n/* unclosed");
  assert.equal(oc.exitCode, 0); assert.equal(oc.stdout, "3\n"); assert.equal(oc.stderr, "EOF encountered in a comment.\n");
  const os = await bcRun(b, '"unclosed');
  assert.equal(os.exitCode, 0); assert.equal(os.stderr, '(standard_in) 1: illegal character: "\n(standard_in) 1: syntax error\n');
  const limited = makeBash({ executionLimits: { maxLoopIterations: 20 } });
  const lr = await bcRun(limited, "while (1) {}\n");
  assert.equal(lr.exitCode, 1);
  assert.match(lr.stderr, /loop iteration limit exceeded/);
});
