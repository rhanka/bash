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

test("S5a review-334 r1 rows: element 0 append, readonly/export literals, subscript errors and literal semantics", () => {
  const rows = [
    ["a=(1 2); a+=3; b=(1 2); b+=y; echo \"${a[@]} ${b[@]}\"",0,"3 2 y 2\n"], ["declare -A m=([0]=p [k]=v); m+=z; echo \"${m[0]} ${m[k]}\"",0,"z v\n"],
    ["readonly ra=(1 2); ra=(3); echo no",1,""], ["readonly -a ra=(1 2); echo \"${ra[@]}\"; ra[0]=x; echo no",1,"1 2\n"],
    ["readonly -a ra=(1 2); ra+=(3); echo no",1,""], ["export ea=(1 2); echo \"${ea[@]}\"",0,"1 2\n"],
    ["a[-1]=x; echo $?; a[1/0]=x; echo $?; a=([1/0]=x); echo $?",0,"1\n1\n1\n"], ["a=(5 6); a=(1 [1/0]=x 3); echo $? \"${a[@]}\"; a+=(7 [-9]=y); echo $? \"${a[@]}\"",0,"1 5 6\n1 5 6\n"],
    ["a=5; a+=(1 [-9]=x); echo $? \"$a\" \"${a[@]}\"",0,"1 5 5\n"], ["a=(5); declare -a a=(1 [1/0]=x); echo $? \"${a[@]}\"",0,"1 1\n"],
    ["a=(5 6); readonly a=(1 [1/0]=x); echo $? \"${a[@]}\"; a=(7); echo no",1,"1 1\n"], ["a=(1 2); a=(x \"${a[@]}\"); a+=(\"${a[@]}\" y); echo \"${a[@]}\"",0,"x 1 2 x 1 2 y\n"],
    ["x=\"1 2\"; e=; a=($x \"$x\" $e); echo \"${#a[@]}\"",0,"3\n"], ["a=([5]=x y [2]=z w); echo \"${a[@]}\"",0,"z w x y\n"],
    ["declare -A m=(k v j); m+=(q \"a b\"); echo \"${#m[@]} ${m[k]} [${m[j]}] ${m[q]}\"",0,"3 v [] a b\n"], ["declare -A m; m=(k [a]=1 z); echo \"${m[k]}\" \"${#m[@]}\"",0,"[a]=1 2\n"],
    ["IFS=:; b=(1 2); x=\"${b[@]}\"; declare -A m=([k]=\"${b[@]}\" j \"${b[*]}\"); echo \"$x|${m[k]}|${m[j]}\"",0,"1 2|1 2|1:2\n"], ["a=5; a+=(1 2); echo \"${a[@]}\"",0,"5 1 2\n"],
    ["declare -u u=(x y); u+=(z); declare -i n=([0]=1+1); echo \"${u[@]} ${n[0]}\"",0,"X Y Z 2\n"], ["a=(1); declare -A a=x b=1; echo $? $b; declare -A m; declare -a m=(1) n=2; echo $? $n",0,"1 1\n1 2\n"],
    ["a=(); declare -A a=(q r); echo \"${a[q]}\"",0,"r\n"], ["readonly r=1; readonly r=2 s=3; echo $? $r \"[$s]\"",0,"1 1 [3]\n"],
    ["a=(1 2); readonly a=x; echo \"${a[@]}\"",0,"1 2\n"], ["false; declare -a x=(1); echo $?",0,"0\n"],
    ["s=7; t=1; export s; echo ok",0,"ok\n"], ["readonly r=1; export r=2 s=3; echo $? $r \"[$s]\"",0,"1 1 [3]\n"],
    ["readonly r=1; readonly r=2; echo $?",0,"1\n"], ["readonly r=1; readonly s=1 r=2; echo $? $s",0,"1 1\n"],
    ["export -a a=x b; readonly -a r=y; a+=z; echo \"[$a] ${#a[@]} [$b] ${#b[@]} [$r] ${#r[@]}\"",0,"[x] 1 [] 0 [y] 0\n"],
  ];
  for (const [s, st, out] of rows) compare(s, st, out);
});

test("S5a review-334 r2 rows: plain target reads in indexed literals and readonly in stages", () => {
  const rows = [
    ["a=5; a=($a 9); echo \"${a[@]}\"",0,"9\n"], ["a=5; a=($a); echo \"[${a[@]}]\" ${#a[@]}",0,"[] 0\n"],
    ["a=5; a=(9 $a); echo \"${a[@]}\"",0,"9 9\n"], ["a=5; declare -a a=($a); echo \"[${a[@]}]\"",0,"[]\n"],
    ["a=(1 2); a=($a 9); a+=(8 $a); echo \"${a[@]}\"",0,"1 9 8 1\n"], ["a=5; a+=($a 9); echo \"${a[@]}\"",0,"5 5 9\n"],
    ["a=(9 8 \"$a\"); b+=(7 ${b}); echo \"${a[@]} ${b[@]}\"",0,"9 8 9 7 7\n"], ["a=5; a=(7 \"x$a\" ${#a} ${a[0]}); echo \"${a[@]}\"",0,"7 x7 1 5\n"],
    ["a=5; a=([2]=7 $a); echo \"${a[@]}\"",0,"7\n"], ["a=5; readonly a=(7 $a $a$a); export b=(6 $b); echo \"${a[@]} ${b[@]}\"",0,"7 7 77 6 6\n"],
    ["a=\"x*\"; a=(9 $a); b=\"x*\"; b=(9 \"$b\"); echo \"${a[@]} ${b[@]}\"",0,"9 x* 9 9\n"], ["a=5; a=(9 \"$(echo $a)\" $a); echo \"${a[@]}\"",0,"9 5 9\n"],
    ["a=5; declare -A a=(k $a); echo \"[${a[@]}]\"",0,"[]\n"], ["a=5; declare -i a=(7 $a); echo \"${a[@]}\"",0,"7 7\n"],
    ["readonly a=x; a=2 | echo hi; echo after",0,"hi\nafter\n"], ["readonly a=x; a=(2) | cat; a[0]=2 | cat; echo after",0,"after\n"],
    ["readonly a=x; a+=2 | cat; declare a=2 | cat; echo after",0,"after\n"], ["a=(1 2); readonly a; a[0]=9 | cat; echo after",0,"after\n"],
    ["readonly a=x; v=$(a=(2); echo inner); echo \"$v\" after",0," after\n"], ["readonly a=x; v=$(echo 1; a=2; echo 2); echo \"[$v]\" after",0,"[1] after\n"],
    ["readonly a=x; a=2 | cat; echo \"after ${PIPESTATUS[@]}\"",0,"after 1 0\n"], ["readonly a=x; echo hi | a=(2); echo \"after ${PIPESTATUS[@]}\"",0,"after 0 1\n"],
    ["readonly a=x; a=2 | a=3; echo \"after ${PIPESTATUS[@]}\"",0,"after 1 1\n"], ["readonly a=x; a=2 b=3 | cat; echo after $b",0,"after\n"],
    ["readonly a=x; v=$(b=$(a=2; echo in); echo \"o$b\"); echo \"[$v]\"",0,"[o]\n"], ["readonly a=x; echo \"$(a=2)$(echo z)\" after",0,"z after\n"],
    ["readonly a=x; for i in 1 2; do echo $i; a=2; echo no; done | cat; echo after",0,"1\nafter\n"],
    ["readonly a=x; for i in 1 2; do echo $i | a=2; echo y$i; done | cat; echo after",0,"y1\ny2\nafter\n"],
    ["readonly a=x; declare -A a=([k]=v) | cat; while a=2; do echo no; done | cat; if a=2; then echo no; fi | cat; echo after",0,"after\n"],
    ["readonly a=x; a=2; echo after",1,""],
  ];
  for (const [s, st, out] of rows) compare(s, st, out);
});

test("S5a maxArrayElements stops literal builds and subscript sets on both cores", () => {
  const cap = [{ name: "maxArrayElements", value: 2n }];
  const rows = [
    ["a=(1 2 3); echo ok", 126, ""], ["a=(1 2); a[2]=x; echo \"${a[@]}\"", 126, ""],
    ["a=(1); a[1]=x; a[2]=y; echo ok", 126, ""], ["a=(1 2); echo \"${a[@]}\"", 0, "1 2\n"],
    ["declare -A m=([a]=1 [b]=2 [c]=3); echo ok", 126, ""],
    ["x='1 2 3'; a=($x); echo ok", 126, ""], ["a=(1 2); a+=(3); echo ok", 126, ""], ["declare -A m=(a 1 b 2 c 3); echo ok", 126, ""],
  ];
  for (const [s, st, out] of rows) compare(s, st, out, cap);
});

if (candidate) test("S5a part-1 gates lifted by part 2 match shipped at every fuel", () => {
  for (const s of ["a=(1); a+=(3)", "readonly ra=(1 2)", "export ea=(1)", "a=([1/0]=x)", "a=([k]=v)", "a=5; a=(\"$a\" 9)", "m=($a 'y z')", "readonly a=x; a=2 | cat", "readonly a=x; v=$(a=2)", "a=(1); declare -A a", "a=(1); readonly a[0]=2", "export -a a=x",
    "declare -i n; a=(1)", "declare -A m=(k v)", "a=([5]=x y)", "readonly r=1; readonly r=2", "a=(1); readonly a=x", "a=(1); echo 'a[*]' \"[@]\" x\"[*]\"", "a=(1 2); echo \"${a[@]}\"'a[*]' \"${a[@]}\"\"[@]\""]) for (const fuel of fuels) assert.deepEqual(exec(candidate, s + "; echo \"$? ${#a[@]} ${a[@]} ${m[@]} $r\"", fuel), exec(shipped, s + "; echo \"$? ${#a[@]} ${a[@]} ${m[@]} $r\"", fuel), s);
});

if (candidate) test("S5a unmodelled forms return unsupported before any effect", () => {
  const rows = ["echo \"${a[@]:0:2}\"", "a=(1); echo \"${a[@]:1}\"", "echo \"${a[*]:1:2}\"", "declare", "readonly", "export",
    "declare -p", "declare -p a", "readonly -p", "local", "declare -n x", "a=(1); unset a[0]", "a=(1 2); unset a[-1]", "echo \"${!a[@]}\"", "echo \"${a[@]//x/y}\"",
    "a=(1 2); a=([0]=x [1]=\"${a[1]}\")", "a=([n=1]=x \"$n\")", "a=([i++]=x)", "a=(1); a=([a]=x)", "a=([0]=\"$(set)\")",
    "a=5; a=(9 \"$(echo $a)$a\")", "a=5; b=1; a=(7 \"$a$b\")", "a=5; a=(7 \"$a\"$a)", "a=5; a=(7 ${a}${a[0]})"];
  for (const s of rows) for (const fuel of [1n, 4096n, fuels.at(-1)]) {
    const r = exec(candidate, s, fuel);
    assert.deepEqual([r.exit, r.status, r.out, r.calls, r.err, r.dirty],
      [2, "completed", "", [], "sh2: unsupported\n", 0], s);
  }
});

if (candidate) test("S5a differential fuzz over array and declare constructs", () => {
  const grammar = ["a=(1 2)", "a=(x 'y z' '')", "a=([2]=p [0]=q)", "a+=v", "a+=(w)", "a[1]=v", "a[0]=v", "b=(1)", "declare -A m=([k]=v [j]='x y')", "declare -a c=(1)", "declare -i n=5", "declare -r rr=1", "export ex=1", "local lo=2", "unset a", "unset m", "\"${a[@]}\"", "\"${a[*]}\"", "${a[@]}", "\"${#a[@]}\"", "\"${#a}\"", "\"${#a[0]}\"", "\"${a[0]}\"", "\"${m[k]}\"", "\"$a\"", "$a", "echo", "cat", "true", "false", "x=1", "\"$x\"", "$?", "if true; then echo i; fi", "for i in 1 2; do echo $i; done", "v=$(echo \"${a[@]}\")", "a=(2) | echo \"${a[@]}\"", "a=(1); echo \"${a[@]}\" | cat", "a=(x \"${a[@]}\")", "m=(k1 v1 k2)", "a=([5]=x y [2]=z w)", "a=(1 [1/0]=z 3)", "readonly a=x", "declare -A a", "a=(${a[*]})", ";", "\n", "|", "&&", "||"];
  let seed = 0x5a5a1234;
  const rng = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296);
  for (let i = 0; i < 800; i++) {
    let s = "";
    for (let j = 0, n = 2 + Math.floor(rng() * 7); j < n; j++)
      s += (j ? " " : "") + grammar[Math.floor(rng() * grammar.length)];
    checkDiff(s, fuels[i % fuels.length]);
  }
});

if (candidate) test("S5a review-334 r2 fuzz: target reads in literals and readonly in stages", () => {
  const grammar = ["a=5", "a=(1 2)", "unset a", "a=($a 9)", "a=(9 $a)", "a+=(8 \"$a\")", "a=(7 ${a} x$a)", "a=([3]=p $a)", "a=(9 \"${a[0]}\" $a)", "declare -a a=($a)", "readonly a=x", "readonly b=1", "a=2", "b=2", "a[0]=3", "a=(4)", "declare a=5", "echo \"${a[@]}\"", "echo \"$a\" \"${#a[@]}\"", "v=$(a=2; echo i)", "echo \"$v\"", "cat", "echo x", "true", "for i in 1; do a=1; echo $i; done", "\"${PIPESTATUS[@]}\"", ";", ";", "|", "|", "&&", "||"];
  let seed = 0x334c0de;
  const rng = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296);
  for (let i = 0; i < 400; i++) {
    let s = "";
    for (let j = 0, n = 3 + Math.floor(rng() * 8); j < n; j++)
      s += (j ? " " : "") + grammar[Math.floor(rng() * grammar.length)];
    checkDiff(s, fuels[i % fuels.length]);
  }
});
