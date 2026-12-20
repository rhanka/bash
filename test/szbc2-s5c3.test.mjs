// S5c-3 differential tests (shipped vs candidate) and random fuzz for output process substitutions `>(...)`.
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
  "echo x > >(cat); echo st:$?; ls /dev",
  "echo x > >(cat > /o); cat /o; ls /dev",
  "printf 'a\\nb\\n' | tee >(tr a-z A-Z) >(wc -l); ls /dev",
  "tee >(echo A) >(echo B) <<< hi; echo $?; ls /dev",
  "echo a > >(echo 1) > >(echo 2); echo $?; echo hi > >(echo a; echo b) > /out; cat /out",
  "echo hi >> >(cat); echo hi >| >(cat); echo hi &> >(cat); echo hi &>> >(cat); echo hi 2> >(tr a-z A-Z) >&2",
  "false; echo >(true) $?; echo hi > >(false; echo c); echo $?; echo hi > >(cat; exit 7); echo $?",
  "echo hi > >(x=2; echo $x); echo \"[$x]\"; echo hi > >(cat); echo $_",
  "echo hi > >(cat) | wc -l; echo hi | tee >(cat) | wc -l; printf 'a\\n' > >(tee /o1) | cat; cat /o1",
  "echo hi > >(tee >(tr a-z A-Z)); echo hi > >(echo $(cat)); x=$(echo hi > >(cat)); echo \"[$x]\"",
  "cat <(echo a) >(cat); ls /dev; echo pre; echo hi > >(foo); echo $?",
  "f(){ z=1; echo hi | tee $1 > /dev/null; return 4; }; f >(cat; echo \"[$z]\"); echo $?; echo hi; > >(echo ran); echo $?",
  "echo hi > >(cat; readonly r=1; r=2); echo $?; echo hi > >(cat) >/dev/null",
  "cat <(echo x) >(echo ran) $((1/0)); echo $?; echo hi > >(echo ran) $((1/0)); echo $?",
  "mkdir /d; echo hi > >(echo ran) > /d; echo $?; echo hi > >(echo ran) < /nope; echo $?; ls /dev",
  "echo hi > >(echo ran) > /dev/full; echo $?; touch /f; echo hi > >(echo ran) 2> /f/x; echo $?",
  "IFS=/; echo >(true); IFS=' '; for i in 1 2 3; do echo $i > >(cat); done; ls /dev",
  "if echo hi > >(cat); then echo t; fi; echo hi > >(cat) && false; echo $?; case x in x) echo k > >(cat);; esac",
  "echo hi > >(cat) 2>&1; echo hi > >(cat) 3> /dev/null; echo $?; (echo hi > >(cat)); { echo g > >(cat); }",
  "set -C; echo hi > >(cat); echo $?",
  // Pre-effect rejections: non-output redirects, compound redirects, assignment/list/command, joined words, depth > 3.
  "echo pre; cat < >(echo a)", "echo pre; echo hi <> >(cat)", "echo pre; echo hi >& >(cat)",
  "echo pre; { echo a; } > >(cat)", "echo pre; if true; then echo a; fi > >(cat)",
  "echo pre; x=>(true)", "echo pre; for i in >(true); do :; done", "echo pre; >(true)",
  "echo pre; echo a>(true)", "echo pre; echo hi > >(cat)x",
  "echo pre; echo hi > >(echo a > >(echo b > >(echo c > >(echo d))))",
  "echo pre; echo hi > >()",
];

test("SZ-BC2 S5c-3 output process substitutions match on both cores at each fuel", () => {
  let unsup = 0;
  for (const s of exact) unsup += diff(s, [], true);
  if (candidate) assert.equal(unsup, 11);
});

test("SZ-BC2 S5c-3 just-bash oracle rows replay on both cores at each fuel", () => {
  const [c, snap] = ["case", "snap"].map(k => JSON.parse(readFileSync(new URL(`./cases/szbc2-s5c3/outproc.${k}.json`, import.meta.url))));
  c.steps.forEach((step, k) => {
    assert.equal(diff(step.script), false);
    const r = exec(shipped, step.script, fuels.at(-1));
    assert.deepEqual([r.exit, r.stdout], [snap.steps[k].exitCode, snap.steps[k].stdout], step.script);
  });
});

test("SZ-BC2 S5c-3 limits trip at the same point on both cores", () => {
  for (const value of [10n, 11n, 12n, 13n, 14n]) diff("echo pre; tee >(echo a) >(echo b) >(echo c) <<< x; echo post", [{ name: "maxFileDescriptors", value }]);
  for (const value of [0n, 1n, 2n]) diff("echo pre; echo hi > >(echo $(cat)); echo $(echo hi > >(cat)); echo post", [{ name: "maxSubstitutionDepth", value }]);
  for (const value of [0n, 1n, 2n]) diff("echo pre; echo hi > >(cat > >(cat)); echo post", [{ name: "maxSubstitutionDepth", value }]);
  for (const value of [1n, 2n, 3n, 4n, 5n, 6n, 7n]) diff("echo pre; echo hi > >(echo a; echo b) | cat; echo post", [{ name: "maxCommandCount", value }]);
  for (const value of [3n, 7n, 12n, 20n]) diff("echo pre; echo abcdefgh > >(cat); echo post", [{ name: "maxOutputSize", value }]);
});

test("SZ-BC2 S5c-3 long runs complete at each fuel", () => {
  diff("for i in $(seq 70); do echo $i > >(cat >> /o); done; wc -l < /o; ls /dev");
  diff("printf '%06000d' 0 > /in; cat /in > >(wc -c); tee >(wc -c) < /in > /dev/null");
});

test("SZ-BC2 S5c-3 random fuzz matches or rejects before effects", () => {
  let seed = 0x5c3;
  const rnd = n => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) % n;
  const pick = a => a[rnd(a.length)];
  const body = d => pick(["cat", "wc -c", "tr a-z A-Z", "echo A; cat", "cat; exit 3", "x=2; echo $x", "foo",
    "cat > /o", "echo $?", "false", "true", ...(d < 1 ? ["tee >(tr a-z A-Z)", "echo $(cat)"] : [])]);
  const outp = d => `>(${body(d)})`;
  const stmt = () => {
    switch (rnd(8)) {
      case 0: return `echo hi > ${outp(0)}`;
      case 1: return `tee ${outp(0)} ${outp(0)} <<< hi`;
      case 2: return `fn ${outp(0)}`;
      case 3: return `echo hi > ${outp(0)} | cat`;
      case 4: return `for i in 1 2; do echo $i > ${outp(0)}; done`;
      case 5: return `cat <(echo a) ${outp(0)}`;
      case 6: return `echo hi > ${outp(0)} ${pick(["$((1/0))", "< /nope", ">> /f", "> /dev/null", ""])}`;
      default: return `if echo ok > ${outp(0)}; then echo y; fi`;
    }
  };
  let ran = 0;
  for (let i = 0; i < 300; i++) {
    const s = "fn(){ echo f | tee $1 > /dev/null; return 2; }; " + [0, 1, 2].map(() => stmt() + pick(["; ", "\n"])).join("") + "echo $? \"$x\"; ls /dev";
    if (!diff(s, [{ name: "maxCommandCount", value: 80n }], true)) ran++;
  }
  if (candidate) assert.ok(ran > 200, `${ran} executed`);
});
