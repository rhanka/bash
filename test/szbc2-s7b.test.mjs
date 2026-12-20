// SZ-BC2 S7b differential tests: alias and function lifetime, shipped vs candidate
// (SZBC2_CORE = unbundled private --features bc2 core) at fuels 1/7/4096/max.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = p => new WebAssembly.Module(readFileSync(p));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];

function exec(mod, script, fuel, opts = {}) {
  let engine;
  const hooks = internal({ onEngine: e => { engine = e; } });
  hooks.kernel.module = mod;
  new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1000000n);
  const shell = engine.Shell.create(vfs, {
    limits: { profile: "contain", overrides: opts.overrides ?? [] },
    grants: { customCommands: true, hostFs: true },
    customCommands: ["foo"],
    env: opts.env ?? [],
    defaultLayout: false,
    trace: false,
    coverage: Boolean(opts.coverage),
  });
  const fiber = engine.Fiber.spawn(shell, undefined, {
    script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false,
  });
  const calls = [], cov = [];
  let step = fiber.run(fuel);
  for (let i = 0; i < 40000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") {
      if (opts.coverage) cov.push(...fiber.takeCoverage(4096));
      step = fiber.run(fuel); continue;
    }
    assert.equal(step.tag, "host-call");
    calls.push(step.val.req.tag);
    step = fiber.resume(step.val.epoch, { tag: "command-exit", val: 0 });
  }
  assert.equal(step.tag, "done");
  if (opts.coverage) cov.push(...fiber.takeCoverage(4096));
  const r = {
    exit: step.val.exitCode,
    status: step.val.status,
    calls,
    dirty: vfs.takeDirty().length,
    env: step.val.env.map(v => `${dec(v.name)}=${dec(v.value)}`),
    out: dec(fiber.takeStdout(65536)),
    err: dec(fiber.takeStderr(65536)),
    ...(opts.coverage ? { cov } : {}),
  };
  fiber[Symbol.dispose]?.(); vfs[Symbol.dispose]?.();
  return r;
}

function compare(script, status, stdout, opts) {
  const want = exec(shipped, script, fuels.at(-1), opts);
  assert.equal(want.exit, status, script);
  if (stdout !== undefined) assert.equal(want.out, stdout, script);
  for (const fuel of fuels) {
    assert.deepEqual(exec(shipped, script, fuel, opts), want, script);
    if (candidate) assert.deepEqual(exec(candidate, script, fuel, opts), want, script);
  }
}

test("S7b function lifetime, unset, nesting, subshells, declaration output and limits", () => {
  const rows = [
    ["f() { echo 1; }; f; f() { echo 2; }; f; unset -f f; f; echo $?", 0, "1\n2\n127\n"],
    ["f() { echo a; }; unset f; f; echo $?", 0, "127\n"],
    ["unset f; f() { echo a; }; f", 0, "a\n"],
    ["f() { g() { echo in; }; g; }; f; g; unset -f g; g; echo $?", 0, "in\nin\n127\n"],
    ["f() { echo 1; }; ( f() { echo 2; }; f ); f", 0, "2\n1\n"],
    ["( h() { echo sub; }; h ); h; echo $?", 0, "sub\n127\n"],
    ["f() { unset -f f; echo alive; }; f; f; echo $?", 0, "alive\n127\n"],
    ["f() { f() { echo 2; }; echo 1; }; f; f", 0, "1\n2\n"],
    ["f() { echo hi; }; type f; f() { echo bye; }; type f; unset -f f; type -t f; echo $?", 0, undefined],
    ["f() { echo -n .; f; }; f", 126, "....", { overrides: [{ name: "maxCallDepth", value: 4n }] }],
    ["a() { echo -n a; b; }; b() { echo -n b; a; }; a", 126, "abab", { overrides: [{ name: "maxCallDepth", value: 4n }] }],
    ["declare -f; echo $?; declare -F; echo $?", 0, "2\n2\n"],
  ];
  for (const [s, st, out, opts] of rows) compare(s, st, out, opts);
});

test("S7b alias lifetime, expansion order, chaining, scoping and limits", () => {
  const rows = [
    ["alias z='echo Z' a='echo A'; alias; alias z='echo Z2'; alias z; unalias a; alias a; echo $?", 0, "alias z='echo Z'\nalias a='echo A'\nalias z='echo Z2'\n1\n"],
    ["alias ev=; alias; alias ev; echo $?", 0, "alias ev=''\n1\n"],
    ["alias a='echo A'; unalias -a nosuch; echo $?; alias", 0, "0\n"],
    ["alias pf='printf'; pf '[%s]' hi; echo off:$?; shopt -s expand_aliases; pf '[%s]' 'x  y' z; echo; 'pf' '[%s]' hi; echo q:$?", 0, "off:127\n[x  y][z]\nq:127\n"],
    ["shopt -s expand_aliases; alias a='b pre'; alias b='echo BEE'; a sub", 0, "BEE pre sub\n"],
    ["shopt -s expand_aliases; alias p='echo '; alias q='hi'; p q", 127, ""],
    ["shopt -s expand_aliases; alias p='echo '; alias q='echo hi'; p q", 0, "hi\n"],
    ["shopt -s expand_aliases; alias echo='echo pre'; echo hi", 0, "pre hi\n"],
    ["shopt -s expand_aliases; alias a='echo 1; echo 2'; a x", 0, "1\n2 x\n"],
    ["shopt -s expand_aliases; f() { echo FN; }; alias f='echo ALIAS'; f; (alias f='echo SUB'; f); f", 0, "ALIAS\nSUB\nALIAS\n"],
    ["shopt -s expand_aliases; alias def='g() { echo from-alias; }'; def; g; type -t g", 0, "from-alias\nfunction\n"],
    ["shopt -s expand_aliases; alias bad='if'; (bad; echo no); echo rc:$?", 0, "rc:1\n"],
    ["shopt -s expand_aliases; alias big='echo AAAAAAAAAA'; big xxxxxxxxxx", 126, "", { overrides: [{ name: "maxStringLength", value: 16n }] }],
    ["shopt -s expand_aliases; alias e='echo PIPE'; e | cat; v=$(e); echo \"v:$v\"", 0, "PIPE\nv:PIPE\n"],
  ];
  for (const [s, st, out, opts] of rows) compare(s, st, out, opts);
});

test("S7b alias coverage order matches shipped", () => {
  if (!candidate) return;
  for (const s of [
    "alias e='echo hi'; alias e; unalias e; shopt -s expand_aliases; alias e='echo hi'; e",
    "shopt -s expand_aliases; alias ea='echo pre'; ea $(echo sub); echo rc:$?",
    "shopt -s expand_aliases; alias eb='echo $(echo inner) post'; eb $(echo sub); echo rc:$?",
    "shopt -s expand_aliases; alias a='b pre'; alias b='echo BEE'; a $(echo sub)",
    "shopt -s expand_aliases; alias m='echo one; echo two'; m $(echo sub)",
    "f() { echo hi; }; f; unset -f f",
  ]) {
    assert.deepEqual(exec(candidate, s, 4096n, { coverage: true }).cov, exec(shipped, s, 4096n, { coverage: true }).cov, s);
  }
});

test("S7b rejects unsupported or dynamic alias definitions pre-effect (B2/B3)", () => {
  if (!candidate) return;
  const rows = [
    ["echo start > /probe-file; shopt -s expand_aliases; alias bad='echo $LINENO'; echo pre; bad; echo post"],
    ["echo start > /probe-file; shopt -s expand_aliases; alias bad='echo $PIPESTATUS'; bad"],
    ["echo start > /probe-file; shopt -s expand_aliases; alias bad='echo $((LINENO))'; bad"],
    ["echo start > /probe-file; shopt -s expand_aliases; alias bad='echo $(echo $LINENO)'; bad"],
    ["echo start > /probe-file; shopt -s expand_aliases; v='eval x'; alias bad=\"$v\"; bad"],
    ["echo start > /probe-file; shopt -s expand_aliases; v='echo hi'; alias bad=\"$v\"; bad"],
    ["echo start > /probe-file; shopt -s expand_aliases; k=bad; alias \"$k\"='echo x'; bad"],
    ["echo start > /probe-file; shopt -s expand_aliases; p='bad=eval x'; alias \"$p\"; bad"],
    ["echo start > /probe-file; shopt -s expand_aliases; alias bad='eval echo x'; bad"],
    ["echo start > /probe-file; shopt -s expand_aliases; alias bad='source f'; bad"],
    ["echo start > /probe-file; shopt -s expand_aliases; alias bad='exec echo x'; bad"],
    ["echo start > /probe-file; shopt -s expand_aliases; BASH_ALIAS_bad='echo $LINENO'; bad"],
    ["echo start > /probe-file; shopt -s expand_aliases; c=alias; $c bad='echo $LINENO'; bad"],
    ["echo start > /probe-file; shopt -s expand_aliases; cd /; alias r='echo x > rel'; r"],
    ["echo start > /probe-file; shopt -s expand_aliases; bad", { env: [{ name: enc("BASH_ALIAS_bad"), value: enc("echo $LINENO"), exported: true }] }],
  ];
  for (const [s, opts] of rows) {
    exec(shipped, s, fuels.at(-1), opts);
    for (const fuel of fuels) {
      const r = exec(candidate, s, fuel, opts);
      assert.deepEqual([r.exit, r.status, r.out, r.err, r.calls, r.dirty], [2, "completed", "", "sh2: unsupported\n", [], 0], s);
    }
  }
});
