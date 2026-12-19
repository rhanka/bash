// SZ-BC2 S5a differential tests: arrays and attribute scopes, shipped vs candidate
// (SZBC2_CORE = unbundled private --features bc2 core) at fuels 1/7/4096/max.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = p => new WebAssembly.Module(readFileSync(p));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];

function exec(mod, script, fuel, overrides = []) {
  let engine;
  const hooks = internal({ onEngine: e => { engine = e; } });
  hooks.kernel.module = mod;
  new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1000000n);
  const shell = engine.Shell.create(vfs, { limits: { profile: "contain", overrides }, grants: { customCommands: true, hostFs: true }, customCommands: ["foo"], env: [], defaultLayout: false, trace: false, coverage: false });
  const fiber = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false });
  const calls = [];
  let step = fiber.run(fuel);
  for (let i = 0; i < 20000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") { step = fiber.run(fuel); continue; }
    assert.equal(step.tag, "host-call");
    calls.push(step.val.req.tag);
    step = fiber.resume(step.val.epoch, { tag: "command-exit", val: 0 });
  }
  assert.equal(step.tag, "done");
  const r = { exit: step.val.exitCode, status: step.val.status, calls, dirty: vfs.takeDirty().length, env: step.val.env.map(v => `${dec(v.name)}=${dec(v.value)}`), out: dec(fiber.takeStdout(65536)), err: dec(fiber.takeStderr(65536)) };
  fiber[Symbol.dispose]?.(); vfs[Symbol.dispose]?.();
  return r;
}

// The candidate either matches shipped exactly, or rejects the whole script as unsupported
// before any effect: exit 2 with no output, no host calls and no fs changes.
function checkDiff(script, fuel) {
  const old = exec(shipped, script, fuel);
  const cur = exec(candidate, script, fuel);
  if (cur.err === "sh2: unsupported\n") {
    assert.deepEqual([cur.exit, cur.status, cur.out, cur.calls, cur.dirty], [2, "completed", "", [], 0], script);
    return;
  }
  assert.deepEqual(cur, old, script);
}

function compare(script, status, stdout, overrides) {
  const want = exec(shipped, script, fuels.at(-1), overrides);
  assert.equal(want.exit, status, script);
  assert.equal(want.out, stdout, script);
  for (const fuel of fuels) {
    assert.deepEqual(exec(shipped, script, fuel, overrides), want, script);
    if (candidate) assert.deepEqual(exec(candidate, script, fuel, overrides), want, script);
  }
}

test("S5a arrays, subscript assignment, expansions and attribute scopes match on both cores", () => {
  compare("a=(1 2 3); echo \"${a[@]}\"; echo \"${#a[@]}\"; echo \"${a[0]}${a[2]}\"", 0, "1 2 3\n3\n13\n"); compare("a=(1 'b c' ''); echo \"${#a[@]}\"; for i in \"${a[@]}\"; do echo \"[$i]\"; done", 0, "3\n[1]\n[b c]\n[]\n");
  compare("a=([3]=x [1]=y); echo \"${a[@]} ${#a[@]} ${a[1]} ${a[3]}\"", 0, "y x 2 y x\n"); compare("a[0]=p; a[2]=q; echo \"${a[@]} ${#a[@]}\"", 0, "p q 2\n");
  compare("a=(1 2); a[1]=9; a[2]=3; echo \"${a[@]} ${#a[@]}\"", 0, "1 9 3 3\n"); compare("a=(ab cde); echo \"${#a[1]} ${#a} ${#a[@]}\"", 0, "3 2 2\n");
  compare("a=(1 2); a[-1]=x; echo \"${a[@]}\"; a=(ab cde); echo \"${#a[-1]}\"", 0, "1 x\n3\n"); compare("echo \"[${a[@]}] [${a[*]}]\"; a=(x); unset a; echo \"[${a[@]}]\"", 0, "[] []\n[]\n");
  compare("a=('x y' z); echo ${a[@]}; echo \"${a[*]}\"; echo \"${a[@]}\"", 0, "x y z\nx y z\nx y z\n"); compare("a=(1 2); b=\"${a[@]}\"; echo \"$b\"; [[ \"${a[@]}\" == \"1 2\" ]]; echo $?", 0, "1 2\n0\n");
  compare("declare -A m=([k]='v v' [z]=''); echo \"${m[k]}|${m[z]}|${#m[@]}\"; m[k]=w; echo \"${m[k]}\"", 0, "v v||2\nw\n"); compare("declare -a a=(1 2); echo \"${a[1]}\"; a[0]=z; echo \"${a[@]}\"", 0, "2\nz 2\n");
  compare("a=(1); a=(2) | echo \"${a[@]}\"; v=$(a=(3); echo \"${a[@]}\"); echo \"$v ${a[@]}\"", 0, "1\n3 1\n"); compare("readonly r=1; echo $r", 0, "1\n");
  compare("readonly r=1; r=2; echo never", 1, ""); compare("local x=1; echo after", 0, "after\n");
  compare("export e=1; echo $e; declare -i n=5; echo \"$n\" | cat; echo \"$n\"", 0, "1\n5\n5\n"); compare("readonly u=1; unset u; echo \"after $?\"", 0, "after 1\n");
  compare("a=(1 2); a+=3; b=(4); echo \"${a[@]} ${b[@]}\"; s=7; t=1; export s", 0, "3 2 4\n"); compare("a[-1]=x; echo $?; k=1/0; a[k]=x; echo $?; declare -i n=1/0; echo $?", 0, "1\n1\n1\n");
  compare("a=(1 2); unset a; echo \"[${a[@]}]\" $?", 0, "[] 0\n"); compare("x=1; declare -a x; echo $x; declare -A y; echo \"[${y[@]}]\" $?", 0, "1\n[] 0\n");
});

test("S5a maxArrayElements stops literal builds and subscript sets on both cores", () => {
  const cap = [{ name: "maxArrayElements", value: 2n }];
  const rows = [
    ["a=(1 2 3); echo ok", 126, ""], ["a=(1 2); a[2]=x; echo \"${a[@]}\"", 126, ""],
    ["a=(1); a[1]=x; a[2]=y; echo ok", 126, ""], ["a=(1 2); echo \"${a[@]}\"", 0, "1 2\n"],
    ["declare -A m=([a]=1 [b]=2 [c]=3); echo ok", 126, ""],
  ];
  for (const [s, st, out] of rows) compare(s, st, out, cap);
});

if (candidate) test("S5a unmodelled forms return unsupported before any effect", () => {
  const rows = ["echo \"${a[@]:0:2}\"", "a=(1); echo \"${a[@]:1}\"", "echo \"${a[*]:1:2}\"", "declare", "readonly", "export",
    "declare -p", "declare -p a", "readonly -p", "local", "declare -n x", "a=(1); unset a[0]", "a=(1 2); unset a[-1]", "echo \"${!a[@]}\"", "echo \"${a[@]//x/y}\"",
    // Part-1 gates, modelled by part 2: wrong output vs shipped otherwise (review-338 F1-F8).
    "a=(1); a+=(3)", "readonly ra=(1 2)", "export ea=(1)", "a=([1/0]=x)", "a=([k]=v)", "a=5; a=(\"$a\" 9)", "m=($a 'y z')", "readonly a=x; a=2 | cat",
    "readonly a=x; v=$(a=2)", "a=(1); declare -A a", "a=(1); readonly a[0]=2", "export -a a=x", "declare -i n; a=(1)", "declare -A m=(k v)", "a=([5]=x y)",
    "readonly r=1; readonly r=2", "a=(1); readonly a=x"];
  for (const s of rows) for (const fuel of [1n, 4096n, fuels.at(-1)]) {
    const r = exec(candidate, s, fuel);
    assert.deepEqual([r.exit, r.status, r.out, r.calls, r.err, r.dirty],
      [2, "completed", "", [], "sh2: unsupported\n", 0], s);
  }
});

if (candidate) test("S5a differential fuzz over array and declare constructs", () => {
  const grammar = ["a=(1 2)", "a=(x 'y z' '')", "a=([2]=p [0]=q)", "a+=v", "a+=(w)", "a[1]=v", "a[0]=v", "b=(1)", "declare -A m=([k]=v [j]='x y')", "declare -a c=(1)", "declare -i n=5", "declare -r rr=1", "export ex=1", "local lo=2", "unset a", "unset m", "\"${a[@]}\"", "\"${a[*]}\"", "${a[@]}", "\"${#a[@]}\"", "\"${#a}\"", "\"${#a[0]}\"", "\"${a[0]}\"", "\"${m[k]}\"", "\"$a\"", "$a", "echo", "cat", "true", "false", "x=1", "\"$x\"", "$?", "if true; then echo i; fi", "for i in 1 2; do echo $i; done", "v=$(echo \"${a[@]}\")", "a=(2) | echo \"${a[@]}\"", "a=(1); echo \"${a[@]}\" | cat", ";", "\n", "|", "&&", "||"];
  let seed = 0x5a5a1234;
  const rng = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296);
  for (let i = 0; i < 800; i++) {
    let s = "";
    for (let j = 0, n = 2 + Math.floor(rng() * 7); j < n; j++)
      s += (j ? " " : "") + grammar[Math.floor(rng() * grammar.length)];
    checkDiff(s, fuels[i % fuels.length]);
  }
});
