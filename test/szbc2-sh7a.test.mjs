// SH7a differential tests: arith_parse, brace builder and pexp builder (shipped vs candidate) at fuels 1/7/4096/max.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = p => new WebAssembly.Module(readFileSync(p));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const before = process.env.SZBC2_BEFORE && load(process.env.SZBC2_BEFORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];
const drain = take => { let s = "", c; while ((c = dec(take(65536)))) s += c; return s; };

function exec(mod, script, fuel, args = [], workCap = null) {
  let engine;
  const hooks = internal({ onEngine: e => { engine = e; } });
  hooks.kernel.module = mod;
  new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1000000n);
  const overrides = workCap === null ? [] : [{ name: "maxWorkUnits", value: BigInt(workCap) }];
  const shell = engine.Shell.create(vfs, { limits: { profile: "contain", overrides }, grants: { customCommands: false, hostFs: false }, customCommands: [], env: [], defaultLayout: false, trace: false, coverage: false });
  const fiber = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: args.map(enc), env: [], replaceEnv: false, rawScript: false });
  let step = fiber.run(fuel);
  for (let i = 0; i < 200000 && step.tag !== "done"; i++) {
    assert.equal(step.tag, "out-of-fuel");
    step = fiber.run(fuel);
  }
  assert.equal(step.tag, "done");
  const r = { exit: step.val.exitCode, status: step.val.status, env: step.val.env.map(v => `${dec(v.name)}=${dec(v.value)}`), out: drain(n => fiber.takeStdout(n)), err: drain(n => fiber.takeStderr(n)) };
  fiber[Symbol.dispose]?.(); vfs[Symbol.dispose]?.();
  return r;
}

const rows = [
  "echo $((2**3**2)) $((-2**2)) $((1+2*3)) $((10%3)) $((1<<4)) $((16>>2)) $((5&3)) $((5|2)) $((5^3)) $((~0))",
  "a=1; echo $((a=b=3)) $a $b $((a+=2, b*=4)) $a $b $((a++)) $((++a)) $((a--)) $((--a))",
  "echo $((1?2:3)) $((0?2:1?4:5)) $((1+2?3:4)) $((0&&1/0)) $((1||1/0)) $((16#ff)) $((010)) $((2#1010))",
  "echo $((08)); echo $?; echo $((1/0)); echo $?; (( 1 + = 2 )); echo $?; (( 1 + )); echo $?; declare -i n=4; n=1+; echo $? $n",
  "a=(10 20 30); a[1+1]=99; echo ${a[0]} ${a[2]}; a[1+]=x; echo $?",
  "echo {a,b}{1,2} {01..03} {-1..1} {a..e..2} {z..a..2} {a,{b,c}}d {a,b\\} [{a,b}] {a,b}[c] {a..} {1..2..}",
  "x=hi; echo {a,b}$x \"{a,b}$x\" {'a',b} {a\\,b,c}; echo {a..Z}; echo $?",
  "printf '[%s]' \"${@#a}\" \"${u:-\"$@\"}\" \"${1:-'s t'}\" x; echo",
  "x=abcdef; echo \"${x:-'q'}\" \"${x:-a\\}b}\" \"${u:-'q'}\" \"${u:-\"q r\"}\" ${x:1:2} ${x: -2} ${x::1} ${x:$((1+1)):2}",
  "f=a/b/c.tar.gz; echo ${f#*/} ${f##*/} ${f%.*} ${f%%.*}; x='a b a'; echo ${x/a/X} ${x//a/X} ${x/#a/X} ${x/%a/X}",
  "x=hello; y=WORLD; echo ${x^} ${x^^} ${x~~} ${y,} ${y,,} ${x@Q} ${x@U}; echo ${#x} ${#u}; pa=1; pb=2; z=pa; echo ${!z} ${!p*}",
  "echo ${}; x=1; echo ${}; echo a${}b; echo ${}${}; echo $((1+2=3)); echo $((0xff*=2)); echo $((1+2=)); echo $((1?2:3=4))",
  "x=hello; ref=x; echo ${!ref@Q}; set -- p q; echo ${!?m}; x=abc; echo ${!x:-${u}}; echo ${!x,}; echo ${!x@K}; echo ${!x:-d}",
  "echo ${!,}; echo ${!,,}; echo ${!%%p}; echo ${!%p}; echo ${!:1:$((2))}; echo ${!:-'s t'}; echo ${!:+a}",
  "echo $((1 2)); echo $((1 + 2 3)); echo $((1:2)); echo $((a b)); echo $((1++2)); echo $((1?2:3:4)); echo $((!0 a=b))",
  "echo $((1?2)); echo $(((1?2))); echo $((,1)); echo $((0x)); echo $((1#1)); echo $((65#1)); echo $((10#)); echo $((123a))",
  "x=abcdef; echo ${x:1:2:3}; echo ${x::1:2}; echo ${x:1 2:3}",
  "set -- p q; echo ${!?[1+1]}",
  "set -- p q; echo ${!0[*]}",
  "set -- p q; echo \"${!0[*]}\"",
  "echo ${*[*]}",
  "echo ${12[*]}",
  "set -- p q; echo \"${!12[*]}\"",
  "set -- p q; echo ${!1[@]} ${!1[*]} ${!1[0]} ${!@[@]} ${!@[*]} ${!*[@]} ${!?[@]}",
  "set -- p q; echo ${1[@]}",
  "set -- p q; echo ${1[*]}",
  "set -- p q; echo ${1[0]}",
  "set -- p q; echo ${@[@]}",
  "set -- p q; echo ${*[0]}",
  "set -- p q; echo ${?[0]}",
  "echo ${!x[}",
  "x=1; echo ${!x[}",
  "echo ${x[}",
  "x=1; echo ${x:-${1[0]}}",
  "a=2; b=3; echo $((3*b*=))",
  "a=2; b=3; echo $((3*b=2))",
  "a=2; b=3; echo $((1+b=2))",
  "a=2; b=3; echo $((0?1:b=2))",
  "a=2; b=3; echo $((1&&b=2))",
  "a=2; b=3; echo $((1||b=2))",
  "echo $((1?))",
  "echo $((1?2:))",
];

test("SH7a arith_parse, brace and pexp builders match shipped across fuels", () => {
  for (const s of rows) {
    const want = exec(shipped, s, fuels.at(-1));
    for (const fuel of fuels) {
      assert.deepEqual(exec(shipped, s, fuel), want, `shipped @${fuel}: ${s}`);
      if (candidate) assert.deepEqual(exec(candidate, s, fuel), want, `cand @${fuel}: ${s}`);
    }
  }
});

test("SH7a deterministic fuzz (seed 0x5EED1234, 600 cases) has no regressions", () => {
  let st = 0x5EED1234 >>> 0;
  const rng = n => { st = (Math.imul(st, 1664525) + 1013904223) >>> 0; return st % n; };
  const pick = a => a[rng(a.length)];
  const arithToks = ["0", "1", "2", "3", "08", "010", "0x", "0xff", "1#1", "10#", "10#abc", "123a", "a", "b", "$a", "$((2))", "+", "-", "*", "/", "%", "**", "++", "--", "!", "~", "&", "|", "^", "<<", ">>", "&&", "||", "==", "!=", "<", ">", "<=", ">=", "?", ":", ",", "=", "+=", "*=", "(", ")", " ", "'a'", "'12'", "'", "${a}"];
  const paramNames = ["", "x", "u", "ref", "#", "!", "?", "1", "12", "@", "*", "-", "$", "a[0]", "0", "x[", "x!"];
  const paramOps = ["", "[@]", "[*]", "[0]", "[1+1]", "[", ":-d", "-d", ":=d", "=d", ":+a", "+a", ":?m", "?m", "#p", "##p", "%p", "%%p", "/a/b", "//a/b", "/#p/q", "/%p/q", ":1", ":1:2", "::1", ": -1", ":1:2:3", ":1 2:3", ":1:$((2))", "^", "^^", ",", ",,", "~", "~~", ",#p", "^[a]", "@Q", "@U", "@L", "@P", "@A", "@K", "@a", "@k", "@u", "@E", "@Z", ":-${u}", ":-${1[0]}", ":-$x", ":-\"$@\"", ":-'s t'", ":-a\\}b"];
  const paramPfx = ["", "!", "#", "!!", "!#"];
  const braceToks = ["{a,b}", "{a,b}{1,2}", "{1..3}", "{01..03}", "{-1..1}", "{a..e..2}", "{z..a..2}", "{a..Z}", "{a,{b,c}}", "{a,b\\}", "[{a,b}]", "{a,b}[c]", "{a..}", "{1..2..}", "{a,b}$x", "\"{a,b}$x\"", "{a\\,b,c}", "{,}", "{}", "{a}"];
  const max = fuels.at(-1);
  for (let i = 0; i < 600; i++) {
    const k = i % 3;
    let s;
    if (k === 0) s = `a=2; b=3; echo $((${Array.from({ length: 1 + rng(5) }, () => pick(arithToks)).join("")}))`;
    else if (k === 1) {
      const nm = pick(paramNames), op = pick(paramOps), q = rng(3) === 0 ? '"' : "", p = pick(paramPfx);
      s = `x=hello; ref=x; set -- p q; echo ${q}\${${p}${nm}${op}}${q}`;
    } else s = `x=hi; echo ${pick(braceToks)}`;
    if (!candidate) continue;
    const want = exec(shipped, s, max);
    const got = exec(candidate, s, max);
    if (before) {
      const bw = exec(before, s, max);
      if (JSON.stringify(bw) === JSON.stringify(want)) assert.deepEqual(got, want, `fuzz[${i}] regression: ${s}`);
      else if (JSON.stringify(got) !== JSON.stringify(want)) assert.deepEqual(got, bw, `fuzz[${i}] diff vs before: ${s}`);
    } else if (got.exit === 2 && got.err === "sh2: unsupported\n") assert.equal(got.out, "", `fuzz[${i}]: ${s}`);
  }
});

test("SH7a work caps match baseline candidate", { skip: !candidate || !before }, () => {
  const max = fuels.at(-1);
  const minCap = (mod, s) => {
    const want = JSON.stringify(exec(mod, s, max));
    let lo = 1, hi = 500;
    while (lo < hi) { const mid = (lo + hi) >> 1; if (JSON.stringify(exec(mod, s, max, [], mid)) === want) hi = mid; else lo = mid + 1; }
    return lo;
  };
  for (const s of [
    "echo {a,b}{1,2}", "echo {a,b}$x",
    "x=abcdef; echo ${x:1:2} ${x:-q} ${#x}",
    "f=a/b/c; echo ${f#*/} ${f##*/}",
    "x=hello; echo ${x^} ${x@Q} ${x//l/L}",
    "unset u; echo ${u:-a} ${u:=b}",
    "x=hello; ref=x; echo \"${!ref@Q}\"",
    "echo $((1+2*3)) $((4*5))", "echo $((2**3**2))", "echo $((a=b=3))",
  ]) assert.equal(minCap(candidate, s), minCap(before, s), `work cap: ${s}`);
});
