// S5b differential tests (shipped vs candidate) and random fuzz for IFS splitting, brace expansion and globbing.
// Run with SZBC2_CORE pointing to the unbundled private --features bc2 core.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = path => new WebAssembly.Module(readFileSync(path));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];
const dir = { kind: "directory", size: 0n, mode: 0o755, mtimeMs: 0n, dev: 1n, ino: 1n };
const file = { kind: "file", size: 1n, mode: 0o644, mtimeMs: 0n, dev: 1n, ino: 2n };
const names = ["b", "a", ".h", "ab"];

// A mounted `/m` lists four entries for every directory read.
function reply({ tag }) {
  if (tag === "stat" || tag === "lstat") return { tag: "ok", val: { tag: "info", val: dir } };
  if (tag === "exists") return { tag: "ok", val: { tag: "flag", val: true } };
  if (tag === "real-path") return { tag: "ok", val: { tag: "path", val: enc("/m") } };
  if (tag === "read-dir-plus") return { tag: "ok", val: { tag: "entries-plus", val: names.map(n => ({ name: enc(n), info: file })) } };
  if (tag === "read-dir") return { tag: "ok", val: { tag: "entries", val: names.map(n => ({ name: enc(n), kind: "file" })) } };
  return { tag: "err", val: "not-found" };
}

function exec(mod, script, fuel, overrides = []) {
  let engine;
  const hooks = internal({ onEngine: e => { engine = e; } });
  hooks.kernel.module = mod;
  new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1000000n);
  const shell = engine.Shell.create(vfs, {
    limits: { profile: "contain", overrides }, grants: { customCommands: true, hostFs: true },
    customCommands: ["foo"], env: [], defaultLayout: false, trace: true, coverage: true,
  });
  vfs.mountHost(enc("/m"), 7);
  const fiber = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false });
  const calls = [];
  let step = fiber.run(fuel);
  for (let i = 0; i < 1000000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") { step = fiber.run(fuel); continue; }
    const { epoch, req } = step.val;
    calls.push(req.tag === "fs-batch" ? req.val.ops.map(o => o.tag).join("+") : req.tag);
    step = fiber.resume(epoch, req.tag === "fs-batch" ? { tag: "fs", val: req.val.ops.map(reply) } : { tag: "command-exit", val: 0 });
  }
  assert.equal(step.tag, "done");
  const out = {
    exit: step.val.exitCode, status: step.val.status, limit: step.val.limitName, calls, dirty: vfs.takeDirty().length,
    env: step.val.env.map(v => `${dec(v.name)}=${dec(v.value)}`), stdout: dec(fiber.takeStdout(1 << 20)), stderr: dec(fiber.takeStderr(65536)),
  };
  fiber[Symbol.dispose]?.(); vfs[Symbol.dispose]?.();
  return out;
}

// Returns true when the candidate rejected the script, which must happen before any effect.
function diff(script, overrides = [], allowUnsup = false) {
  const base = exec(shipped, script, fuels.at(-1), overrides);
  let unsup = false;
  for (const fuel of fuels) {
    assert.deepEqual(exec(shipped, script, fuel, overrides), base, `shipped @${fuel}: ${script}`);
    if (!candidate) continue;
    const cur = exec(candidate, script, fuel, overrides);
    if (allowUnsup && cur.stderr === "sh2: unsupported\n") {
      assert.deepEqual([cur.exit, cur.stdout, cur.calls.length, cur.dirty], [2, "", 0, 0], script);
      unsup = true;
    } else assert.deepEqual(cur, base, `cand @${fuel}: ${script}`);
  }
  return unsup;
}

const split = [
  "x='a b  c'; printf '<%s>' $x; echo", "IFS=:; x='a:b::c:'; printf '<%s>' $x; echo", "IFS=': '; x=' a : b::c '; printf '<%s>' $x; echo",
  "IFS=; x='a b'; printf '<%s>' $x; echo", "IFS=x; x=axxb; printf '<%s>' $x ''; echo", "x=''; printf '<%s>' $x \"$x\" ''$x; echo",
  "IFS=,; x=a,b; for i in $x {c,d}; do echo $i; done", "IFS=' :'; x=' a: :b '; printf '<%s>' $x; echo", "x='a  b'; touch a1; echo $x*",
];
const brace = [
  "echo {a,b} x{a,b}y a{,}b {,} x{,} {a,b}\"\" {a,{b,c}}d {a,b}{1,2}", "echo {1..5} {5..1} {a..e} {1..10..3} {a..e..2} {1..3..0}",
  "echo {01..3} {-2..2} {001..010..3} {-5..5..-2} {1..-1} {0..10..2} {10..0..3} {a..z..5} {z..a..5}",
  "echo '{a,b}' {'a',b} {a\\,b,c} \"{a,b}\"{c,d} {a,b\\} {{a,b},c} {a,b}{c,{d,e}}",
  "echo { a,b } {a..} {..a} {1..2..} {1.5..3} {aa..cc} {,a} {a,} {a} {} {a,b a{b }{ {a,b}{ [{a,b}] {a,b}] {a,b}[c]",
  "x={a,b}; y=a*; echo \"$x\" \"$y\"", "touch ab b; echo {a,b}*", "for i in {a..c}{1,2}; do echo $i; done",
  "echo {a..Z}; echo $?; echo {Z..a} *; echo $?", "echo {a..Z} | cat; echo $?", "x=$(echo {a..Z}); echo \"[$x]\" $?",
  "echo $((1/0)) * {a,b}; echo $?", "echo {1..3} | cat; x=$(echo {1..3} *); echo \"$x\"",
  "echo {1..10000} | wc -w", "echo {1..5000}{a,b} | wc -w", "echo a; echo {1..10001}; echo b",
  "x='a b'; echo {1,2}$x \"{1,2}$x\" {$x,b} {a,b}\"$x\" {a,b}${x}; set -- p q; echo {a,b}$# {a,b}$?; x=*; echo {a,b}$x",
  "set -u; x=1; echo {a,b}$x; echo {a,b}$nope; echo after", "echo {a,b}$nope; set -u; echo {a,b}$nope2; echo after",
  "touch k1 k2; echo k{1,2}*; x=''; printf '<%s>' $x \"$x\" ''$x; echo",
];
// Every abort path (brace sequence, arithmetic, bad substitution) followed by a split, globbed or assigned word.
const aborts = [
  "x='a b'; echo {a..Z}; for i in $x; do echo \"[$i]\"; done", "touch ab ac; echo {a..Z}; for i in a*; do echo \"[$i]\"; done",
  "x='a b'; echo {Z..a}; for i in $x {c,d}; do echo \"<$i>\"; done", "echo {a..Z}; for i in $IFS; do echo \"($i)\"; done",
  "echo {a..Z}; x=$x; echo \"[$x]\"", "x='a b'; echo $((1/0)); for i in $x a*; do echo \"[$i]\"; done",
  "x='a b'; y=ab; echo ${#y:1}; touch ab; for i in $x a*; do echo \"[$i]\"; done; echo {a..Z} $x; printf '<%s>' $x a*",
];
const glob = [
  "touch a b .h; echo * .*; echo ?; echo ??? [ab]*", "touch ab ac; echo a? a[bc] a[!b] a[^b] [[:alpha:]]* [[:digit:]]",
  "echo nomatch* *.md [z] a[ [a ]x a]b", "touch 'a b' 'a*'; echo a*; echo a\\* 'a'* \"a*\"; for f in a*; do echo \"[$f]\"; done",
  "mkdir -p d/e; touch d/e/f d/.g; echo d/*/* d/.* d/* */e /usr/* /dev/n* /*", "touch a b; for i in * [ab] x{1..2}; do echo $i; done",
  "touch a; x=a; echo $x* \"$x\"* '$x'* \"*\"a [*] *x*y*z* **", "touch a b; echo * > out; cat out; echo *; x=*; echo \"$x\" $x",
  "echo /m/* /m/a* /m/.* /m/[ab]", "for f in /m/?; do echo $f; done; echo /m/*b",
  "touch ab ac; echo a? a[^b] a[!b]; echo a[bc] a[^b] a*; for i in a? a[^b]; do echo $i; done",
];

test("SZ-BC2 S5b splitting, braces and globs match on both cores at each fuel", () => {
  let unsup = 0;
  for (const s of [...split, ...brace, ...aborts, ...glob]) unsup += diff(s, [], true);
  if (candidate) assert.equal(unsup, 0);
  // Conservative rejections: parameters beyond plain names, substitutions and tilde in a brace word,
  // a mixed-case range in a list, a long brace word, unset-variable checks in nested contexts.
  const rejected = ["echo {a,b}$1", "echo {a,b}${x:-y}", "echo {a,$(echo b)}", "echo ~{a,b}", "for i in {a..Z}; do :; done",
    "echo " + "{a,b}".repeat(30), "set -u; echo x | echo {a,b}$nope"];
  if (candidate) for (const s of rejected) assert.equal(diff(s, [], true), true, s);
});

test("SZ-BC2 S5b limits trip at the same point on both cores", () => {
  for (const value of [9999n, 10000n, 10001n]) diff("echo a; echo {1..10000} | wc -w; echo b", [{ name: "maxBraceExpansionResults", value }]);
  for (const value of [3n, 4n, 5n]) diff("echo {a,b}{c,d}; echo z", [{ name: "maxBraceExpansionResults", value }]);
  for (const value of [1n, 2n, 3n, 4n, 8n]) diff("touch a b c; echo z; echo * /m/*", [{ name: "maxGlobOperations", value }]);
  for (const value of [2n, 3n, 4n]) diff("touch a b c; echo z; echo * {x,y}", [{ name: "maxArrayElements", value }]);
  for (const value of [2n, 3n]) diff("echo z; for i in {a,b,c}; do echo $i; done; for i in *; do echo $i; done", [{ name: "maxArrayElements", value }]);
  for (const value of [2n, 3n, 4n]) diff("echo z; echo {abc,d} {1..100}", [{ name: "maxStringLength", value }]);
});

test("SZ-BC2 S5b work limits trip at one point for every fuel", () => {
  if (!candidate) return;
  for (const s of ["touch a b c; echo * {1..50} /m/*; echo $?", "for i in {a..z}*; do echo $i; done"]) {
    for (const value of [20n, 60n, 120n, 400n]) {
      const o = [{ name: "maxWorkUnits", value }];
      const base = exec(candidate, s, fuels.at(-1), o);
      for (const fuel of fuels.slice(0, 3)) assert.deepEqual(exec(candidate, s, fuel, o), base, `${s} @${fuel}/${value}`);
    }
  }
});

test("SZ-BC2 S5b random split, brace and glob fuzz matches or rejects before effects", () => {
  let seed = 0x5b;
  const rnd = n => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) % n;
  const pick = a => a[rnd(a.length)];
  const atom = () => pick(["a", "b", "*", "?", "[ab]", "[!a]", "{a,b}", "{1..3}", "{x,{y,z}}", "'*'", "\"?\"", "\\*", "$x", "\"$x\"", "{a..Z}", "{", "}", ",", "..", ""]);
  const word = () => Array.from({ length: 1 + rnd(3) }, atom).join("") || "''";
  const setup = () => pick(["", "touch a b ab .h; ", "mkdir d; touch d/a; ", "IFS=,; ", "IFS=' :'; "]);
  let ran = 0;
  for (let i = 0; i < 300; i++) {
    const x = pick(["x='a b'; ", "x='*'; ", "x=a,b; ", "x=; "]);
    const s = setup() + x + pick([`echo ${word()} ${word()}`, `for i in ${word()} ${word()}; do echo $i; done`, `printf '<%s>' ${word()}; echo`, `echo ${word()} | cat`]) + "; echo $?";
    if (!diff(s, [], true)) ran++;
  }
  if (candidate) assert.ok(ran > 240, `${ran} executed`);
});
