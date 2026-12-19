// SZ-BC2 S3b differential tests: parameter expansion, special parameters and set -u,
// shipped vs candidate (SZBC2_CORE = unbundled private --features bc2 core) at fuels 1/7/4096/max.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = p => new WebAssembly.Module(readFileSync(p));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];

// A stream read to its end: a final diagnostic can arrive in a later chunk.
const drain = take => { let s = "", c; while ((c = dec(take(65536)))) s += c; return s; };

function exec(mod, script, fuel, overrides = [], args = []) {
  let engine;
  const hooks = internal({ onEngine: e => { engine = e; } });
  hooks.kernel.module = mod;
  new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1000000n);
  const shell = engine.Shell.create(vfs, { limits: { profile: "contain", overrides }, grants: { customCommands: true, hostFs: true }, customCommands: ["foo"], env: [], defaultLayout: false, trace: false, coverage: false });
  const fiber = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: args.map(enc), env: [], replaceEnv: false, rawScript: false });
  const calls = [];
  let step = fiber.run(fuel);
  for (let i = 0; i < 200000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") { step = fiber.run(fuel); continue; }
    calls.push(step.val.req.tag);
    step = fiber.resume(step.val.epoch, { tag: "command-exit", val: 0 });
  }
  assert.equal(step.tag, "done");
  const r = { exit: step.val.exitCode, status: step.val.status, calls, dirty: vfs.takeDirty().length, env: step.val.env.map(v => `${dec(v.name)}=${dec(v.value)}`), out: drain(n => fiber.takeStdout(n)), err: drain(n => fiber.takeStderr(n)) };
  fiber[Symbol.dispose]?.(); vfs[Symbol.dispose]?.();
  return r;
}

// The candidate matches shipped exactly or rejects the whole script before any effect.
function checkDiff(script, fuel, args) {
  const old = exec(shipped, script, fuel, [], args);
  const cur = exec(candidate, script, fuel, [], args);
  if (cur.err === "sh2: unsupported\n") {
    assert.deepEqual([cur.exit, cur.status, cur.out, cur.calls, cur.dirty], [2, "completed", "", [], 0], script);
    return false;
  }
  assert.deepEqual(cur, old, script);
  return true;
}

function compare(script, status, stdout) {
  const want = exec(shipped, script, fuels.at(-1));
  assert.equal(want.exit, status, script);
  assert.equal(want.out, stdout, script);
  for (const fuel of fuels) {
    if (candidate) assert.deepEqual(exec(candidate, script, fuel), want, script);
  }
}

test("S3b expansion forms, special parameters and field rules match on both cores", () => {
  const rows = [
    ["x=abc; echo ${x:-d} ${u:-d e} \"${u:-d e}\" ${x:+y} ${u:+y} ${u-w}", 0, "abc d e d e y w\n"],
    ["echo ${u=5} $u; echo ${v:=a b}; echo \"$v\"", 0, "5 5\na b\na b\n"],
    ["x=héllo; echo ${#x} ${#u}; x=abcdef; echo ${x:1} ${x:1:2} ${x: -2} ${x:(-3):2} ${x::1}", 0, "5 0\nbcdef bc ef de a\n"],
    ["f=a/b/c.tar.gz; echo ${f#*/} ${f##*/} ${f%.*} ${f%%.*}", 0, "b/c.tar.gz c.tar.gz a/b/c.tar a/b/c\n"],
    ["x='a b a'; echo ${x/a/X} ${x//a/X} ${x/#a/X} ${x/%a/X} \"${x//a/}\"", 0, "X b a X b X X b a a b X  b \n"],
    ["x=hello; y=WORLD; echo ${x^} ${x^^} ${x~~} ${y,,} ${y,} ${x^^[lo]}", 0, "Hello HELLO HELLO world wORLD heLLO\n"],
    ["x=y; y=z; pa=1; pb=2; echo ${!x} ${!p*}", 0, "z pa pb\n"],
    ["set -- a b c d e f g h i j k; echo $# $1 ${10} ${11} ${#11}", 0, "11 a j k 1\n"],
    ["set -- 'a b' c; for i in $@; do echo \"[$i]\"; done; for i in \"$@\" $*; do echo \"<$i>\"; done", 0, "[a]\n[b]\n[c]\n<a b>\n<c>\n<a>\n<b>\n<c>\n"],
    ["set -- 'a b' c; IFS=:; echo \"$*\"; for i in $* ${u:-p:q r}; do echo \"[$i]\"; done", 0, "a b:c\n[a b]\n[c]\n[p]\n[q r]\n"],
    ["set -- a b c; echo ${@:2} \"${@:2:1}\" ${*:1:2} ${#@}; printf '[%s]' \"${@#a}\" \"${@/b/X}\" x; echo", 0, "b c b a b 5\n[][b][c][a][X][c][x]\n"],
    ["printf '[%s]' \"${@#a}\" \"${u:-\"$@\"}\" x; echo", 0, "[x]\n"],
    ["false; echo $? ${?} ${#?}; echo $- | wc -c", 0, "1 1 1\n4\n"],
    ["echo \"${x:-'q'}\" ${x:-'q'} \"${x:-\"q r\"}\" ${x:-a\\ b} \"${x:-a\\}b}\"", 0, "q q q r a b a}b\n"],
    ["touch ab ac; echo ${u:-a*} \"${u:-a*}\" ${u:-'a*'}; x='a  b'; echo ${u:-$x} \"${u:-$x}\"", 0, "ab ac a* a*\na b a  b\n"],
    ["x=abc; [[ $x == ${x%c}* ]] && echo m; [[ aXb == ${u:-\"a*\"}b ]]; echo $?; [[ ${#x} -eq 3 ]]; echo $?", 0, "m\n1\n0\n"],
    ["x=abc; y=${x%c}d; z=\"${x/b/ }\"; echo \"$y[$z]\" pre${x#a}post; echo ${x:1:1} | cat", 0, "abd[a c] prebcpost\nb\n"],
    ["x=\"it's\"; echo ${x@Q} ${x@U}; x=abcdef; echo ${x:$((1+1)):2}", 0, "$'it\\'s' IT'S\ncd\n"],
  ];
  for (const [s, st, out] of rows) compare(s, st, out);
});

test("S3b errors: set -u, ? and = operators, bad substitutions and arithmetic match on both cores", () => {
  const rows = [
    ["set -u; echo a; echo $nope; echo after", 1, "a\n"], ["set -u; echo ${nope:-d} ${nope-d} \"$@\" $#; echo ${#nope}; echo no", 1, "d d 0\n"],
    ["set -o nounset; x=1; y=${nope%x}; echo no", 1, ""], ["set -u; set +u; echo \"[$nope]\"", 0, "[]\n"],
    ["echo $nope; set -u; echo $((nope + 1)); echo no", 1, "\n"], ["x=1; echo ${x?bad}; echo ${y:?no y here}; echo no", 1, "1\n"],
    ["if true; then echo ${u?gone}; fi; echo no", 1, ""], ["echo ${u:=q} \"$u\"; echo ${1:=z}; echo no", 1, "q q\n"],
    ["echo ${x/}; echo $? next", 0, "\n0 next\n"], ["x=abc; v=$(echo ${x/}); echo \"[$v]\" $?", 0, "[abc] 0\n"],
    ["x=abcdef; echo ${x:1/0}; echo $?", 0, "1\n"], ["x=abc; echo ${x:i++}; echo $i", 0, "abc\n1\n"],
  ];
  for (const [s, st, out] of rows) compare(s, st, out);
});

if (candidate) test("S3b unmodelled forms return unsupported before any effect", () => {
  const rows = ["echo a; echo ${x:-$(echo no)}", "echo a; echo ${x:-`echo no`}", "echo a; echo x$@y", "echo a; echo ${x?} | cat",
    "echo a; z=$(echo ${u:=v})", "echo a; [[ -n ${@} ]]", "set -u; echo a; for i in 1; do echo $nope; done", "set -u; echo a; echo $x | cat",
    "set -u; echo a; v=$(echo $x)", "set -u; echo a; [[ -n $x ]]", "echo a; if true; then echo $x; fi; set -u", "echo a; echo ${a[0]}", "echo a; echo ${x:-{a,b}}"];
  for (const s of rows) for (const fuel of [1n, 4096n, fuels.at(-1)]) {
    const r = exec(candidate, s, fuel);
    assert.deepEqual([r.exit, r.status, r.out, r.calls, r.err, r.dirty], [2, "completed", "", [], "sh2: unsupported\n", 0], s);
  }
});

if (candidate) test("S3b work limits trip at one point for every fuel, and long runs complete", () => {
  const rows = ["x=abcabc; for i in 1 2 3; do echo ${x//b/XY} ${x:1:2} ${#x} \"${x%c}\"; done", "set -- a b c; echo ${@:2} \"${*/a/q}\"",
    "set -u; x=1; echo ${x:-$y} $x; echo $nope", "echo ${u:?gone}", "echo ${x/}; echo $? ${x:-a b}"];
  for (const s of rows) for (let w = 1; w < 200; w += 3) {
    const ov = [{ name: "maxWorkUnits", value: BigInt(w) }];
    const want = exec(candidate, s, fuels.at(-1), ov);
    for (const fuel of fuels.slice(0, 3)) assert.deepEqual(exec(candidate, s, fuel, ov), want, `${s} @${fuel} ${w}`);
  }
  const long = "x=" + "ab".repeat(2000) + "; for i in " + Array.from({ length: 1500 }, (_, k) => k).join(" ") + "; do y=${x//a/c}; z=${y:$i:3}; done; echo ${#y} $z";
  for (const fuel of [1n, fuels.at(-1)]) assert.equal(exec(candidate, long, fuel).out, "4000 bcb\n");
  for (const n of [1n, 5n, 12n, 40n]) for (const s of rows) {
    const ov = [{ name: "maxStringLength", value: n }];
    assert.deepEqual(exec(candidate, s, 7n, ov), exec(shipped, s, 7n, ov), s);
  }
});

if (candidate) test("S3b differential fuzz over parameter expansion forms", () => {
  const P = ["x", "u", "e", "1", "10", "@", "*", "#", "?", "!x"];
  const O = ["", ":-w", "-w", ":=v", "=v", ":+a b", "+'q'", ":?", "?m", "#", "##*/", "%.*", "%%b*", "/a/X", "//a/", "/#a/Y", "/%c", "^", "^^", ",,", "~", ":1", ":1:2", ": -2", ":$((1))", "@Q", ":-$x", ":-\"$@\"", ":-'s t'", ":-*"];
  const S = ["x='a b/c.d'", "e=", "set -- 'p q' r", "set -u", "IFS=:", "unset x", "echo", "printf '[%s]'", "for", "y=", "[[", "true |", "z=$("];
  let seed = 0x53b0c0de, hit = 0;
  const r = n => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) % n);
  const W = () => {
    const p = P[r(P.length)], e = p[0] === "!" ? "${!x}" : "${" + p + O[r(O.length)] + "}";
    return [e, `"${e}"`, `a${e}b`, `"a${e}"`, "$" + (p[0] === "!" ? "-" : p)][r(5)];
  };
  for (let i = 0; i < 600; i++) {
    let s = "";
    for (let j = 0, n = 2 + r(5); j < n; j++) {
      const h = S[r(S.length)];
      s += h === "for" ? `for i in ${W()} ${W()}; do echo "[$i]"; done; ` : h === "[[" ? `[[ -n ${W()} ]]; echo $?; `
        : h === "z=$(" ? `z=$(echo ${W()}); echo "$z"; ` : h === "y=" ? `y=${W()}; echo "<$y>"; `
        : ["echo", "printf '[%s]'", "true |"].includes(h) ? `${h} ${W()} ${W()}; ` : `${h}; `;
    }
    if (checkDiff(s + "echo end $?", fuels[i % 4], r(2) ? ["a1", "", "c 3"] : [])) hit++;
  }
  assert.ok(hit > 150, String(hit));
});
