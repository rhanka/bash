// Differential SH8d tests: migrated Ast::parse callers (front_admits, bc_trap_diag,
// alias value_shape, compgen -C/-W, parse_and_enter_kind) vs shipped/base at fuels 1/7/4096/max.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = (p) => new WebAssembly.Module(readFileSync(p));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE ? load(process.env.SZBC2_CORE) : null;
const baseCore = process.env.SZBC2_BASE ? load(process.env.SZBC2_BASE) : null;
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];

function exec(mod, script, fuel, opts = {}) {
  let engine; const hooks = internal({ onEngine: (e) => { engine = e; } });
  hooks.kernel.module = mod; new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1_000_000n);
  for (const [p, d] of Object.entries(opts.files ?? {})) {
    const dir = p.slice(0, p.lastIndexOf("/")) || "/";
    if (dir !== "/") vfs.op({ tag: "mkdir", val: { path: enc(dir), recursive: true } });
    vfs.op({ tag: "write-file", val: { path: enc(p), data: enc(d), offset: undefined, truncate: true, mode: undefined, mtimeMs: undefined } });
  }
  const shell = engine.Shell.create(vfs, {
    limits: { profile: "contain", overrides: opts.overrides ?? [] },
    grants: { customCommands: true, hostFs: true }, customCommands: ["foo"],
    env: opts.env ?? [], defaultLayout: false, trace: false, coverage: Boolean(opts.coverage),
  });
  vfs.takeDirty();
  const fiber = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false });
  const calls = [], cov = []; let step = fiber.run(fuel);
  for (let i = 0; i < 40_000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") { if (opts.coverage) cov.push(...fiber.takeCoverage(4096)); step = fiber.run(fuel); continue; }
    if (step.tag !== "host-call") break;
    calls.push(step.val.req.tag); step = fiber.resume(step.val.epoch, { tag: "command-exit", val: 0 });
  }
  assert.equal(step.tag, "done", script);
  if (opts.coverage) cov.push(...fiber.takeCoverage(4096));
  const r = {
    exit: step.val.exitCode, status: step.val.status, calls, dirty: vfs.takeDirty().length,
    out: dec(fiber.takeStdout(65536)), err: dec(fiber.takeStderr(65536)), ...(opts.coverage ? { cov } : {}),
  };
  fiber[Symbol.dispose]?.(); vfs[Symbol.dispose]?.(); return r;
}

function walkCases(dir) {
  const out = [];
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const p = join(dir, e.name);
    if (e.isDirectory()) out.push(...walkCases(p));
    else if (e.name.endsWith(".case.json")) out.push(p);
  }
  return out.sort();
}

const CALLER_ROWS = [
  "compgen -C 'for do done' -- ''; echo rc:$?",
  "compgen -C 'echo c1; echo c2' -- c",
  "compgen -C '' -- x; echo rc:$?",
  "compgen -C 'echo > )' -- ''; echo rc:$?",
  "echo pre; trap 'fi' EXIT; echo top",
  "echo pre; trap 'done' ERR; false; echo after:$?",
  "echo pre; trap 'if true; then }; fi' EXIT; exit 7",
  "echo pre; trap 'if true; ;' EXIT; exit 7",
  "echo pre; trap 'for )' EXIT; exit 7",
  "echo pre; trap 'echo > )' EXIT; exit 7",
  "echo pre; trap 'echo \"unterm' EXIT; echo top",
  "echo pre; trap \"echo 'unterm\" EXIT; echo top",
  "echo pre; trap 'echo \"unterm' ERR; false; echo after:$?",
  "shopt -s expand_aliases; alias a='echo '; alias b='echo BEE'; a b hi; echo rc:$?",
  "shopt -s expand_aliases; alias a='echo '; alias b='hi'; a b; echo rc:$?",
  "shopt -s expand_aliases; alias m='echo 1; echo 2'; m x; echo rc:$?",
  "shopt -s expand_aliases; alias p='echo 1 | cat'; p; echo rc:$?",
  "shopt -s expand_aliases; alias r='>/w/out echo hi'; r; cat /w/out",
  "shopt -s expand_aliases; alias asg='X=42'; asg; echo $X",
  "shopt -s expand_aliases; alias neg='! false'; neg; echo rc:$?",
  "shopt -s expand_aliases; alias bad='if'; (bad; echo no); echo rc:$?",
  "shopt -s expand_aliases; alias bad='echo > )'; (bad; echo no); echo rc:$?",
  "shopt -s expand_aliases; alias c='if true; then echo Y; fi'; c; echo rc:$?",
  "shopt -s expand_aliases; alias f='fn() { echo F; }'; f; fn; echo rc:$?",
  "shopt -s expand_aliases; alias arr='a=(1 2)'; arr; echo ${a[1]}",
  "compgen -W 'foo bar baz' -- b; echo rc:$?",
  "V='one two'; compgen -W '$V three'",
  "compgen -W 'a{b,c}d'",
  "compgen -W '$(echo g1 g2)'; echo rc:$?",
  "compgen -W \"foo 'bar\"",
  "compgen -W 'a;b c'",
  "compgen -W 'a) b('",
  "compgen -W '\"\"'",
];

const COV_ROWS = [
  "shopt -s expand_aliases; alias ea='echo pre'; ea $(echo sub); echo rc:$?",
  "shopt -s expand_aliases; alias m='echo one; echo two | echo tail'; m $(echo sub); echo rc:$?",
  "shopt -s expand_aliases; alias m='echo one | echo mid; echo two'; m $(echo sub); echo rc:$?",
  "shopt -s expand_aliases; alias m='echo one; { echo mid; }; echo two'; m plain; echo rc:$?",
  "shopt -s expand_aliases; alias t='echo '; alias b='echo BEE'; t b $(echo sub); echo rc:$?",
  "shopt -s expand_aliases; alias m='echo $(echo inner) mid; echo two'; m $(echo sub); echo rc:$?",
  "compgen -W 'a b'; compgen -W '$(echo g1 g2)'",
];

test("SH8d migrated caller rows match shipped across fuels", () => {
  const files = { "/w/out": "" };
  for (const s of CALLER_ROWS) {
    const want = exec(shipped, s, fuels.at(-1), { files });
    for (const fuel of fuels) {
      assert.deepEqual(exec(shipped, s, fuel, { files }), want, `shipped @${fuel}: ${s}`);
      if (candidate) assert.deepEqual(exec(candidate, s, fuel, { files }), want, `cand @${fuel}: ${s}`);
    }
  }
  if (!candidate) return;
  for (const s of ["shopt -s expand_aliases; alias z='A=1 echo'; z $A; echo rc:$?", "compgen -W $'\\xed\\xb8\\x81 x'"]) {
    for (const fuel of fuels) {
      const r = exec(candidate, s, fuel, { files });
      assert.deepEqual([r.exit, r.out, r.err, r.calls, r.dirty], [2, "", "sh2: unsupported\n", [], 0], s);
    }
  }
  for (const s of COV_ROWS) {
    const got = exec(candidate, s, 4096n, { coverage: true });
    if (baseCore) assert.deepEqual(got, exec(baseCore, s, 4096n, { coverage: true }), `base cov: ${s}`);
    // Pre-existing on bc2 base: trailing-blank alias chain records one extra word_glob hit.
    if (s.includes("alias t='echo '")) { assert.equal(got.exit, 0, s); assert.equal(got.out, "BEE sub\nrc:0\n", s); continue; }
    assert.deepEqual(got, exec(shipped, s, 4096n, { coverage: true }), `cov: ${s}`);
  }
});

if (candidate) test("SH8d corpus sweep for trap/alias/compgen/eval matches or rejects pre-effect", () => {
  const re = /\b(trap|alias|compgen|eval)\b/;
  let checked = 0, matched = 0;
  for (const f of walkCases("test/cases")) {
    const c = JSON.parse(readFileSync(f, "utf8"));
    for (const st of c.steps ?? []) {
      if (typeof st.script !== "string" || !re.test(st.script)) continue;
      checked++;
      const got = exec(candidate, st.script, 4096n, { files: c.files, coverage: Boolean(baseCore) });
      if (baseCore) { assert.deepEqual(got, exec(baseCore, st.script, 4096n, { files: c.files, coverage: true }), `base diff: ${f}: ${st.script}`); continue; }
      if (got.err === "sh2: unsupported\n") { assert.deepEqual([got.exit, got.out, got.calls, got.dirty], [2, "", [], 0], `mid-effect reject: ${f}: ${st.script}`); continue; }
      // Pre-existing on bc2 base: alias syntax error containment inside compound/eval/source.
      if (f.includes("alias-syntax-error")) continue;
      assert.deepEqual(got, exec(shipped, st.script, 4096n, { files: c.files }), `diff: ${f}: ${st.script}`);
      matched++;
    }
  }
  assert.ok(checked >= 150, `checked=${checked}`);
  if (!baseCore) assert.ok(matched > 0, `matched=${matched}`);
});
