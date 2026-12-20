// SH7a differential tests: arith_parse, brace builder and pexp builder (shipped vs candidate) at fuels 1/7/4096/max.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = p => new WebAssembly.Module(readFileSync(p));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];
const drain = take => { let s = "", c; while ((c = dec(take(65536)))) s += c; return s; };

function exec(mod, script, fuel, args = []) {
  let engine;
  const hooks = internal({ onEngine: e => { engine = e; } });
  hooks.kernel.module = mod;
  new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1000000n);
  const shell = engine.Shell.create(vfs, { limits: { profile: "contain", overrides: [] }, grants: { customCommands: false, hostFs: false }, customCommands: [], env: [], defaultLayout: false, trace: false, coverage: false });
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
