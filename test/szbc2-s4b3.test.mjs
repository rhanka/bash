// S4b-3 differential tests (shipped vs candidate) and random fuzz for functions, return, loop jumps and compound redirects.
// Run with SZBC2_CORE pointing to the unbundled private --features bc2 core.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = path => new WebAssembly.Module(readFileSync(path));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];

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
  const fiber = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false });
  const calls = [];
  let step = fiber.run(fuel);
  for (let i = 0; i < 100000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") { step = fiber.run(fuel); continue; }
    calls.push(step.val.req.tag);
    step = fiber.resume(step.val.epoch, { tag: "command-exit", val: 0 });
  }
  assert.equal(step.tag, "done", script);
  const out = {
    exit: step.val.exitCode, status: step.val.status, limit: step.val.limitName, calls, dirty: vfs.takeDirty().length,
    env: step.val.env.map(v => `${dec(v.name)}=${dec(v.value)}`), stdout: dec(fiber.takeStdout(65536)), stderr: dec(fiber.takeStderr(65536)),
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

const exact = [
  "f() { echo a; }; f; f; function g { echo g; }; g; function h() { echo h; }; h; f() { echo y; }; f",
  "f() { echo $1 $#; return 3; echo no; }; f x y; echo $? $#; f() { }; f; echo $?; f() { return; }; false; f; echo $?",
  "f() { return abc; echo after; }; f; echo $?; return; echo $?; f() { return -1; }; f; echo $?; f() { return 300 x; }; f; echo $?",
  "f(){ for i in 1 2 3; do if [ $i = 2 ]; then return 7; fi; echo $i; done; }; for k in a b; do f; echo $? $k; done",
  "f(){ n=$1; echo $n; [ $n -gt 0 ] && f $((n-1)); }; f 3; f(){ f; }; f",
  "a(){ b; }; b(){ a; }; a", "f(){ echo \"$@\"; echo \"$*\"; }; set -- a b; f 1 \"2 3\"; echo $1 $#",
  "f(){ echo in; } ; f > o.txt; cat o.txt; echo x | { f; }; x=$(f); echo \"[$x]\"; f | cat; f(){ cat; }; echo piped | f",
  "g(){ x=1; }; ( g; echo $x ); echo ${x:-unset}; (h(){ echo h; }); h; x=$(k(){ echo k; }; k); echo $x; k",
  "f(){ false; }; f; echo $?; f && echo y || echo n; ! f; echo $?; if f; then :; else echo e; fi; while f; do :; done",
  "f(){ echo $1; }; for i in 1 2; do f $i; done | cat; f\nf a\nf() {\necho nl\n}\nf; function g\n{ echo g; }; g",
  "for i in 1 2 3; do echo $i; break; done; echo $?; for i in 1 2; do for j in a b; do echo $i$j; continue 2; done; done; echo $?",
  "while true; do while true; do break 2; done; echo no; done; echo $?; for i in 1 2 3; do case $i in 2) continue;; esac; echo $i; done",
  "i=0; while [ $i -lt 5 ]; do i=$((i+1)); [ $i = 2 ] && continue; [ $i = 4 ] && break; echo $i; done; for i in 1 2; do break 5; done",
  "for ((i=0;i<4;i++)); do [ $i = 1 ] && continue; [ $i = 3 ] && break; echo $i; done; until false; do false; break; done; echo $?",
  "for i in a b; do for j in 1 2; do if [ $j = 2 ]; then continue 2; fi; { echo $i$j; } ; done; done; for i in 1; do false; continue; done; echo $?",
  "{ echo a; echo b; } > o; cat o; ( echo s ) > o; cat o; for i in 1 2; do echo $i; done > o; cat o",
  "if true; then echo t; fi >> o; if true; then echo u; fi >> o; cat o; case a in a) echo c;; esac 2> e > o; cat o",
  "{ cat; cat; } <<EOF\nx\ny\nEOF\necho z; while false; do :; done < nofile; echo $?; { echo a; } > /nodir/o; echo $?",
  "f(){ echo in; }; { f; f; } > o; cat o; echo x > a; { cat; } < a; for i in 1 2; do cat; done < a; ( exit 3 ) > o; echo $?",
  "x=1; { echo $x; } > o && cat o; { echo q; } > o || echo f; true && { echo r; } > o; cat o; { :; } > o; echo $?",
  "{ echo a; } > o | cat", "[[ a ]] > o", "f() { echo a; } > o; f", "for i in 1; do { break; } > o; done", "{ exit 3; } > o; echo n",
  "f(){ exit 3; }; f", "f(){ (return 2); }; f", "f(){ echo a | return 2; }; f", "f(){ { return 4; } | cat; }; f; echo $?",
  "for i in 1; do { break; } | cat; done", "for i in 1; do echo $(break); done", "f(){ break; }; for i in 1 2; do f; done",
  "f(){ echo $FUNCNAME; }; f", "f(){ local x=1; }; f", "cd(){ :; }", "f() ( echo sub ); f", "break; echo $?", "for i in 1; do break x; done",
  "f() {", "function", "f(", "f() x", "while true; do break | cat; done", "for i in 1; do break > o; done",
  "( echo ${x:?boom}; echo no ); echo after",
];

test("SZ-BC2 S4b-3 functions, loop jumps and compound redirects match on both cores at each fuel", () => {
  let unsup = 0;
  for (const s of exact) unsup += diff(s, [], true);
  // Only the stated rejections: redirects on a pipeline stage, a condition, a definition or an escaping compound,
  // `exit`/`return` crossing a stage, subshell or substitution, a fatal expansion in a subshell, dynamic loop jumps, call variables, `local`, builtin names.
  if (candidate) assert.equal(unsup, 24);
});

test("SZ-BC2 S4b-3 limits trip at the same point on both cores", () => {
  const s = "f() { echo $1; return 2; }; f a; for i in 1 2 3; do [ $i = 2 ] && continue; f $i; break; done; { f b; } > o; cat o";
  for (const value of [1n, 2n, 3n, 4n, 5n, 6n, 8n, 10n, 12n]) diff(s, [{ name: "maxCommandCount", value }]);
  for (const value of [1n, 2n, 5n, 30n]) diff("f(){ echo -n .; f; }; f; echo x", [{ name: "maxCallDepth", value }]);
  for (const value of [1n, 2n, 3n]) diff("while true; do continue; done", [{ name: "maxLoopIterations", value }]);
});

test("SZ-BC2 S4b-3 long recursion and long loops complete at each fuel", () => {
  diff("f(){ n=$1; [ $n -gt 0 ] && f $((n-1)) || echo bottom; echo $1; }; f 60", [], false);
  diff("n=0; while true; do n=$((n+1)); [ $n -lt 300 ] && continue; break; done; echo $n", [], false);
});

test("SZ-BC2 S4b-3 random function and loop jump fuzz matches or rejects before effects", () => {
  let seed = 0x4b53;
  const rnd = n => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) % n;
  const pick = a => a[rnd(a.length)];
  const leaf = () => pick(["echo a", "true", "false", "x=1", "echo $x", "(exit 2)", "foo", "echo \"$?\"", "f", "g p q", "echo $# $1",
    "return 3", "return", "break", "continue", "break 2", "cat o"]);
  const gen = d => {
    if (d > 2) return leaf();
    switch (rnd(10)) {
      case 0: return `for v in 1 2; do ${gen(d + 1)}; ${gen(d + 1)}; done`;
      case 1: return `while ${pick(["true", "false", "[ -z \"$x\" ]"])}; do ${gen(d + 1)}; break; done`;
      case 2: return `if ${gen(d + 1)}; then ${gen(d + 1)}; ${rnd(2) ? "else " + gen(d + 1) + ";" : ""} fi`;
      case 3: return `${gen(d + 1)} ${pick(["&&", "||", "|"])} ${gen(d + 1)}`;
      case 4: return `{ ${gen(d + 1)}; } ${pick(["> o", ">> o", "< o", "", "2> e"])}`;
      case 5: return `${pick(["f", "g", "function h"])}() { ${gen(d + 1)}; ${gen(d + 1)}; }`;
      case 6: return `case ${pick(["a", "b"])} in a) ${gen(d + 1)};; *) ${gen(d + 1)};; esac`;
      case 7: return `( ${gen(d + 1)} )`;
      default: return leaf();
    }
  };
  let ran = 0;
  for (let i = 0; i < 300; i++) {
    const s = "f() { echo f$#; }; " + [0, 1, 2].map(() => gen(0) + pick(["; ", "\n"])).join("") + "f x; g; echo $?";
    if (!diff(s, [{ name: "maxCallDepth", value: 8n }, { name: "maxLoopIterations", value: 50n }], true)) ran++;
  }
  if (candidate) assert.ok(ran > 100, `${ran} executed`);
});
