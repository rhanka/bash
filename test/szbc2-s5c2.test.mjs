// S5c-2 differential tests (shipped vs candidate) and random fuzz for process substitutions and `$(< file)`.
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
  "cat <(echo hi) <(printf 'a\\n\\nb\\n\\n'); echo <(true) <(true)x; ls -a /dev; ls /dev/fd; echo $?",
  "cat <(ls /dev/fd) <(ls /dev/fd); cat <(cat <(echo in)); echo $(cat <(echo n)) \"$(cat <(echo q))\"",
  "false; echo <(true) $?; cat <(echo a; exit 3); echo $?; x=1; cat <(x=2; echo $x); echo $x",
  "f(){ cat $1; cat $1; return 2; }; f <(echo r); echo $?; g(){ cat \"$@\"; echo <(true); }; g <(echo 1) <(echo 2)",
  "echo <(echo a) <(echo $((1/0))) x; echo $?; echo <(true) $((1/0)); echo $?; cat <(echo a) > /nodir/x; echo $?; ls /dev",
  "(echo <(true); exit <(true)); echo $?; { cat <(echo g); }; (cat <(echo s)); echo <(true) | cat; cat <(echo p) | cat",
  "for i in $(seq 70); do cat <(echo $i) >> o; done; wc -l < o; while cat <(echo w); false; do :; done; ls /dev",
  "if cat <(echo c); then echo t; fi; cat <(echo a) && cat <(echo b) || echo no; case x in x) cat <(echo k);; esac",
  "IFS=/; echo <(true); IFS=' '; printf '%s\\n' <(echo a) <(echo b) <(echo c) <(echo d); echo <(echo a) $(cat /dev/fd/63)",
  "echo pre; cat <(foo); cat <(echo é; printf 'x\\0y')",
  "x=$(< f); echo \"[$x]\" $?; printf 'hi\\n\\n' > f; echo $(< f) \"$( <f )\"x $? x=$(<f); mkdir d; y=$(< d); echo $?",
  "echo 'a  b*' > f; touch ab; echo $(< f) \"$(< f)\"; x=$(< f) y=1; echo $? \"$x\"; [[ $(< f) == 'a  b*' ]] && echo m",
  "echo w > f; cat <<E\n$(< f)z\nE\ncat <<< $(<f); case $(< f) in w) echo W;; esac; for i in $(< f) $(< nofile); do echo $i; done",
  "echo k > f; IFS=k; echo x$(<f)x; IFS=' '; echo $(< ./f) $(< /f) $(< ../f); f(){ echo $(< f); }; f | cat",
  // Rejected before any effect: output and redirected process substitutions, `/dev` and joined forms.
  "echo pre; echo x > >(cat)", "echo pre; cat < <(echo a)", "echo pre; echo $(< /dev/null)",
  "echo pre; echo a<(true)b<(true)", "echo pre; x=<(true)", "echo pre; for i in <(true); do :; done",
  "echo pre; <(true)", "echo pre; echo $(echo $(echo $(cat <(echo d))))",
  // A subshell body is not arithmetic; the shorthand counts as a substitution level (limit sweep below).
  "echo <((true)); cat <((echo hi)); echo $?; echo hi > f; echo $(echo $(< f)) \"$(cat <(cat < f))\"",
  // Rejected before any effect: shorthand forms that are not modelled, and words joined to `<(` or `>(`.
  ...["$(< \"f\")", "$(< 'f')", "$(< \\f)", "$(0< f)", "$(< f;)", "`< f`", "$(< f\n)", "$(< f # c\n)", "$(< a!b)"]
    .map(t => `echo hi > f; echo hi > a!b; echo "[${t}]"`),
  "echo hi > é; echo \"[$(< é)]\"", "echo hi > f; cat <<E\n[$(< \"f\")]\nE", "echo pre; cat <(< f)",
  ...["\"a\"", "'a'", "a=1; echo $a", "x=", "$(echo a)", "\\a", "é", "a", "a>(true)"].map(w => `echo pre; echo ${w}<(true)`),
];

test("SZ-BC2 S5c-2 process substitutions and the file shorthand match on both cores at each fuel", () => {
  let unsup = 0;
  for (const s of exact) unsup += diff(s, [], true);
  // `echo x > >(cat)` is admitted after S5c-3.
  if (candidate) assert.equal(unsup, 28);
});

test("SZ-BC2 S5c-2 just-bash oracle rows replay on both cores at each fuel", () => {
  const [c, snap] = ["case", "snap"].map(k => JSON.parse(readFileSync(new URL(`./cases/szbc2-s5c2/proc.${k}.json`, import.meta.url))));
  c.steps.forEach((step, k) => {
    assert.equal(diff(step.script), false);
    const r = exec(shipped, step.script, fuels.at(-1));
    assert.deepEqual([r.exit, r.stdout], [snap.steps[k].exitCode, snap.steps[k].stdout], step.script);
  });
});

test("SZ-BC2 S5c-2 limits trip at the same point on both cores", () => {
  for (const value of [10n, 11n, 12n, 13n, 14n]) diff("echo pre; cat <(echo a) <(echo b) <(echo c); echo post", [{ name: "maxFileDescriptors", value }]);
  const s = "echo pre; cat <(cat <(echo a)) $(cat <(echo b)); echo post";
  for (const value of [0n, 1n, 2n, 3n]) diff(s, [{ name: "maxSubstitutionDepth", value }]);
  for (const value of [0n, 1n, 2n]) diff("echo hi > f; echo pre; echo $(< f); echo $(echo $(< f)); echo post", [{ name: "maxSubstitutionDepth", value }]);
  for (const value of [1n, 2n, 3n, 4n, 5n, 6n, 7n]) diff("echo pre; cat <(echo a; echo b) <(echo c) | cat; echo post", [{ name: "maxCommandCount", value }]);
  const f = "seq 20 > f; echo abcdefgh > g; echo pre; echo $(< g) \"$(<g)\"; echo $(< f); echo post";
  for (const value of [3n, 7n, 9n, 40n, 60n]) diff(f, [{ name: "maxStringLength", value }]);
  for (const value of [3n, 8n, 9n, 100n]) diff(f, [{ name: "maxInputBytes", value }]);
  for (const value of [3n, 7n, 12n, 20n]) diff("echo pre; cat <(echo abcdefgh); echo post", [{ name: "maxOutputSize", value }]);
});

test("SZ-BC2 S5c-2 long runs complete at each fuel", () => {
  diff("n=0; while [ $n -lt 80 ]; do n=$(cat <(echo $((n+1)))); done; echo $n; printf '%05000d' 0 > f; x=$(< f); echo ${#x} $(cat <(true) | wc -c)");
  diff("printf '%06000d' 0 > f; cat <(cat f) | wc -c; echo $(cat <(cat < f) | wc -c)");
});

test("SZ-BC2 S5c-2 random fuzz matches or rejects before effects", () => {
  let seed = 0x5c2;
  const rnd = n => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) % n;
  const pick = a => a[rnd(a.length)];
  const leaf = () => pick(["echo a b", "printf 'x\\n\\n'", "true", "false", "exit 2", "cat f", "echo q > f", "ls /dev/fd",
    "foo", "echo $?", "echo $((1/0))", "seq 3", "cat <<< hs", "x=3; echo $x"]);
  const proc = d => d < 2 && !rnd(4) ? `<(cat ${proc(d + 1)})` : `<(${leaf()})`;
  const short = () => pick(["$(< f)", "\"$(<f)\"", "$( < g )", "x$(<nofile)y"]);
  const arg = () => rnd(3) ? proc(0) : short();
  const stmt = () => {
    switch (rnd(8)) {
      case 0: return `cat ${arg()} ${arg()}`;
      case 1: return `echo ${arg()} $?`;
      case 2: return `fn ${proc(0)} ${arg()}`;
      case 3: return `wc -l ${proc(0)} | cat`;
      case 4: return `for i in 1 2; do cat ${proc(0)}; done`;
      case 5: return `x=${short()}`;
      case 6: return `cat ${proc(0)} ${pick(["$((1/0))", "> /nodir/o", ">> f", ""])}`;
      default: return `if cat ${proc(0)} > /dev/null; then echo y; fi`;
    }
  };
  let ran = 0;
  for (let i = 0; i < 300; i++) {
    const s = "echo g > g; fn(){ cat $1; echo \"[$2]\"; return 3; }; " + [0, 1, 2].map(() => stmt() + pick(["; ", "\n"])).join("") + "echo $? \"$x\"; ls /dev";
    if (!diff(s, [{ name: "maxCommandCount", value: 80n }], true)) ran++;
  }
  if (candidate) assert.ok(ran > 200, `${ran} executed`);
});
