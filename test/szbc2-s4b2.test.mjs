// S4b-2 differential tests (shipped vs candidate) and random fuzz for case, the remaining loop forms and select.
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
  "case a in a) echo A;; esac; case a in (a) echo A;; (b|a) echo B;; esac; case a\nin a) echo x;; esac",
  "case a in a|b) echo 1;;& *) echo 2;;& x) echo 3;& y) echo 4; esac; echo $?",
  "case a in b) echo 1;& a) echo 2;& c) echo 3;; d) echo 4;; esac; case a in\na)\necho x\n;;\nesac\ncase a in esac; echo $?",
  "false; case x in x) echo $?;; esac; case y in x) ;; esac; echo $?; false; case a in a) ;& b) echo $?;; esac",
  "case a in a) false;;& b) echo no;; esac; echo $?; case a in a) false;;& a) ;; esac; echo $?; false; case a in a) ;;& b) ;; esac; echo $?",
  "case a in a) echo x\nesac\ncase a in a) echo; ;; esac; case a in a);; esac;echo $?; case a in a) false;;esac;echo $?",
  "case \"*\" in \"*\") echo q;; esac; case ab in a?) echo g;; esac; case a in [a) echo 1;; esac; p='a*'; case abc in \"$p\") echo l;; $p) echo m;; esac",
  "case $(echo a) in a) echo s; esac; case $(exit 3) in *) echo $?;; esac; case $u in \"\") echo e;; esac; case ${u:-d} in d) echo d;; esac",
  "case a in a) case b in b) echo n;; esac;; esac; for i in 1 2; do case $i in 1) echo one;; *) echo o;; esac; done",
  "case a in a) echo 1 ;; esac | cat; case a in a) echo x | cat;; esac; case a in a) x=1;; esac; echo $x; case a in a) ! true;; esac; echo $?",
  "case a in a) true && false;; esac; echo $?; case a in a) { echo g; } ;; esac; case a in a) (echo s);; esac; case a in a) (echo z) esac",
  "case a in a) foo;; esac; echo $?; case 'a b' in 'a b') echo sp;; esac; case a in *) echo \"${x:-u}\";; esac",
  "case", "case a", "case a in", "case a in a", "case a in a) echo x", "case a in a) echo;; b", "case a in a|", "case a in ;; esac",
  "echo a ;; echo b", "case esac in esac) echo e;; esac", "echo $(case a in a) echo i;; esac)", "case a in @(a)) echo;; esac",
  "set -- p q; for x; do echo $x; done; for y do echo $y; done; for z\ndo echo $z; done; for w\nin a; do echo $w; done",
  "for x; do echo $x; done; echo $?; for x in a b;\ndo echo $x; done",
  "set -- 'a b'; for x; do echo $x; done; for x do echo $x; done; for x\ndo echo $x; done; for x\nin \"$@\"; do echo $x; done",
  "set -- 'a b' '' 'c*'; for x; do echo \"[$x]\"; done; for x; do case $x in a) echo A;; b) echo B;; 'a b') echo S;; esac; done",
  "IFS=:; set -- 'a:b' '' ' a ' 'x\ty'; for x; do echo \"[$x]\"; done; IFS=' '; set -- ' a ' 'x\ty'; for x do echo \"[$x]\"; done",
  "IFS=; set -- 'a b' '' c; for x; do echo \"[$x]\"; done; echo $#",
  "IFS=:; set -- a '' b ':a' 'a::b' '::'; for x; do echo \"[$x]\"; done",
  "set -- ' a  b ' $'\\t'; for x; do echo \"[$x]\"; done",
  "set --; for x; do echo no; done; echo $?; set -- '' ' '; false; for x; do echo no; done; echo $?",
  "echo > ca; echo > cb; set -- 'c*' 'z*'; for x; do echo $x; echo \"$x\"; done",
  "for (( i = 0 ; i < 2 ; i++ )); do echo $i; done; for ((i=0;i<2;i++)) do echo $i; done; for ((i=0;i<2;i++))\ndo echo $i; done",
  "for((;;)); do echo a; exit 2; done", "for ((;;)) ; do echo a; exit; done", "for ((i=1/0;;)); do echo a; done; echo $?",
  "for ((;1/0;)); do echo a; done; echo $?", "for ((i=0;i<1;i=1/0)); do echo a; done; echo $?",
  "for ((i=0;i<2;i++)); do false; done; echo $?; false; for ((i=0;i<1;i++)); do echo $?; done; for ((;0;)); do :; done; echo $?",
  "for ((i=0,j=0;i<2;i++,j+=2)); do echo $i$j; done; x=5; for ((;x--;)); do echo $x; done; echo $i",
  "for ((i=0;i<2;i++)); do echo; done | cat; for ((i=0;i<2;i++)); do ((i)) && echo t; done",
  "for ((a;b)); do :; done", "for ((;;;)); do exit 1; done", "((a;b))", "for ((i=0; i<;i++)); do :; done; echo $?", "for ((",
  "select x in a; echo $?", "select", "echo a; select x", "select x in a; do echo; done", "select x; do :; done", "for select in a; do echo $select; done",
  "false; if then echo a $?; fi; false; if then :; else echo b; fi; echo $?", "i=0; while do echo x; exit 4; done", "until do echo x; exit 5; done",
  "if true; then :; elif then echo e; fi; if false; then :; elif then echo e; fi; echo $?", "if then fi", "if then echo; else fi", "while do done",
  "if { false; } then :; else echo e; fi; while (false) do :; done; echo $?; if true; then (echo a) fi; if true; then { echo a; } fi",
  "for i in a; do (echo $i) done; if true; then if true; then echo a; fi fi; { (echo a) }; if [[ a ]] then echo a; fi; if ((1)) then echo b; fi",
  "if (true) && (false) then :; else echo e; fi; until (true) do :; done", "if true; then :; fi fi", "if true; then :; fi then",
  "while false; do :; done done", "if (true) elif", "(echo a) echo", "{ { echo a; } }",
];

test("SZ-BC2 S4b-2 case, loop forms and select match on both cores at each fuel", () => {
  let unsup = 0;
  for (const s of exact) unsup += diff(s, [], true);
  // Only the stated rejections: diagnostics outside EOF, case in a substitution, extglob groups, C-style headers
  // without exactly two `;`, and two shipped parser quirks (root `;;` and `case esac)` now match in S4c).
  if (candidate) assert.equal(unsup, 10);
});

test("SZ-BC2 S4b-2 limits trip at the same point on both cores", () => {
  const s = "case a in a) echo a;;& *) echo b;; esac; for ((i=0;i<3;i++)); do echo $i; done; set -- x; for v; do echo $v; done";
  for (const value of [1n, 2n, 3n, 4n, 5n, 6n, 8n, 10n]) diff(s, [{ name: "maxCommandCount", value }]);
  for (const value of [1n, 2n, 3n]) diff("for ((i=0;;i++)); do echo $i; done", [{ name: "maxLoopIterations", value }]);
  for (const value of [1n, 2n]) diff("case abcd in abcd) echo y;; esac", [{ name: "maxStringLength", value }]);
  const imp = "set -- a 'b c' '' d; for v; do echo $v; done; for v in $@; do echo $v; done";
  for (const value of [3n, 4n, 5n, 6n]) diff(imp, [{ name: "maxArrayElements", value }]);
  for (const value of [3n, 4n, 5n, 6n]) diff(imp, [{ name: "maxStringLength", value }]);
  for (const value of [4n, 5n, 6n]) diff(imp, [{ name: "maxCommandCount", value }]);
});

test("SZ-BC2 S4b-2 random case and loop fuzz matches or rejects before effects", () => {
  let seed = 0x4b52;
  const rnd = n => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) % n;
  const pick = a => a[rnd(a.length)];
  const leaf = () => pick(["echo a", "true", "false", "x=1", "echo $x", "(exit 2)", "foo", "echo \"$?\"", "set -- 'p q' '' 'c*'", "echo $#"]);
  const pat = () => pick(["a", "b", "*", "?", "[ab]", "\"$x\"", "$x", "''", "a|b", "(a)", "x*"]);
  const gen = d => {
    if (d > 2) return leaf();
    switch (rnd(9)) {
      case 0: {
        const items = [0, 1, 2].slice(0, 1 + rnd(3)).map(() => `${pat()}) ${rnd(3) ? gen(d + 1) : ""}${pick([";;", ";&", ";;&", ";;"])}`);
        return `case ${pick(["a", "$x", "\"$x\"", "ab", "''", "$(echo b)"])} in ${items.join(" ")} esac`;
      }
      case 1: return `for v${pick(["", ";", "\n", " in a b;"])} do ${gen(d + 1)}; done`;
      case 2: return `for ((i${d}=0; i${d}<${rnd(3)}; i${d}++)); do ${gen(d + 1)}; done`;
      case 3: return `if ${rnd(3) ? gen(d + 1) + ";" : ""} then ${gen(d + 1)}; ${rnd(2) ? "else " + gen(d + 1) + ";" : ""} fi`;
      case 4: return `${gen(d + 1)} ${pick(["&&", "||", "|"])} ${gen(d + 1)}`;
      case 5: return `( ${gen(d + 1)} )`;
      case 6: return `while ${pick(["false;", "(false)", "[[ -n '' ]]"])} do ${gen(d + 1)}; done`;
      default: return leaf();
    }
  };
  let ran = 0;
  for (let i = 0; i < 300; i++) {
    const s = [0, 1, 2].map(() => gen(0) + pick(["; ", "\n"])).join("");
    if (!diff(s, [], true)) ran++;
  }
  if (candidate) assert.ok(ran > 200, `${ran} executed`);
});
