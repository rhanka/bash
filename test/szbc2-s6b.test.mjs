// SZ-BC2 S6b differential tests: nested argv (env, xargs, find -exec, time),
// custom commands (outcomes, grants, delays, cancel), and timeout (deadline, nesting,
// long pipe flush, dynamic sh -c), shipped vs candidate at fuels 1/7/4096/max.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = p => new WebAssembly.Module(readFileSync(p));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];

function exec(mod, script, fuel, opts = {}) {
  const { overrides = [], grants = { customCommands: true, hostFs: true, realSleep: true }, customCommands = ["foo"], customExit = 0, customOut = "custom\n", customOutcome = "exit", files = {}, cancelAt = 0, checkDelay = false } = opts;
  let engine;
  const hooks = internal({ onEngine: e => { engine = e; } });
  hooks.kernel.module = mod; new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1000000n);
  for (const [p, data] of Object.entries(files)) {
    const dir = p.slice(0, p.lastIndexOf("/"));
    if (dir) vfs.op({ tag: "mkdir", val: { path: enc(dir), recursive: true, mode: undefined } });
    vfs.op({ tag: "write-file", val: { path: enc(p), data: data instanceof Uint8Array ? data : enc(data), offset: undefined, truncate: true, mode: undefined, mtimeMs: undefined } });
  }
  const shell = engine.Shell.create(vfs, { limits: { profile: "contain", overrides }, grants, customCommands, env: [], defaultLayout: false, trace: false, coverage: false });
  const fiber = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false });
  const calls = [];
  let step = fiber.run(fuel), yields = 0;
  for (let i = 0; i < 40000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") { yields++; step = fiber.run(fuel); continue; }
    assert.equal(step.tag, "host-call");
    const { epoch, req } = step.val;
    calls.push(req.tag === "custom-command" ? `custom:${req.val.name}:${req.val.args.map(dec).join(",")}` : req.tag);
    if (checkDelay) {
      assert.equal(fiber.run(fuel).tag, "out-of-fuel");
      assert.throws(() => fiber.resume(epoch - 1n, { tag: "completed" }), { code: "stale-epoch" });
      if (mod === candidate) assert.throws(() => fiber.resume(epoch, req.tag === "custom-command" ? { tag: "completed" } : { tag: "command-exit", val: 0 }), { code: "bad-state" });
    }
    if (cancelAt === calls.length) { step = { tag: "done", val: fiber.cancel("aborted") }; break; }
    if (req.tag === "custom-command") {
      if (customOutcome === "denied") step = fiber.resume(epoch, { tag: "denied" });
      else if (customOutcome === "failed") step = fiber.resume(epoch, { tag: "failed", val: enc("boom\n") });
      else {
        const data = req.val.inputLen > 0n ? fiber.readCallInput(epoch, 0, 65536) : enc(customOut);
        if (data.length > 0) fiber.pushCallData(epoch, "stdout", data);
        step = fiber.resume(epoch, { tag: "command-exit", val: customExit });
      }
    } else if (req.tag === "sleep") step = fiber.resume(epoch, { tag: "completed" });
    else assert.fail(`unexpected host req: ${req.tag}`);
    if (checkDelay) assert.throws(() => fiber.resume(epoch, { tag: "completed" }), { code: step.tag === "done" ? "bad-state" : "stale-epoch" });
  }
  assert.equal(step.tag, "done", script);
  const r = { exit: step.val.exitCode, status: step.val.status, calls, env: step.val.env.map(v => `${dec(v.name)}=${dec(v.value)}`), out: dec(fiber.takeStdout(65536)), err: dec(fiber.takeStderr(65536)) };
  fiber[Symbol.dispose]?.(); vfs[Symbol.dispose]?.();
  return { r, yields };
}

function compare(script, exit, stdout, opts = {}) {
  const want = exec(shipped, script, fuels.at(-1), opts).r;
  assert.equal(want.exit, exit, script);
  if (stdout !== undefined) assert.equal(want.out, stdout, script);
  for (const fuel of fuels) {
    assert.deepEqual(exec(shipped, script, fuel, opts).r, want, `shipped ${script} @${fuel}`);
    if (candidate) assert.deepEqual(exec(candidate, script, fuel, opts).r, want, `candidate ${script} @${fuel}`);
  }
}

test("S6b nested argv, custom commands, and timeout match shipped across fuels", () => {
  const opts = { files: { "/d/a": "1", "/d/b": "2" }, checkDelay: true };
  for (const [s, ex, out] of [
    ["timeout 1 echo a", 0, "a\n"],
    ["echo a | timeout 1 cat", 0, "a\n"],
    ["timeout 1 foo", 0, "custom\n"],
    ["timeout 0.05 sleep 2; echo rc=$?", 0, "rc=124\n"],
    ["timeout 1 sleep 0.05; echo rc=$?", 0, "rc=0\n"],
    ["timeout 0.05 timeout 0.2 sleep 1; echo rc=$?", 0, "rc=124\n"],
    ["env echo a", 0, "a\n"],
    ["env A=1 echo a", 0, "a\n"],
    ["X=1; env -i foo; echo $X", 0, "custom\n1\n"],
    ["env -u X echo a", 0, "a\n"],
    ["timeout -s TERM -k 1 1 echo a", 0, "a\n"],
    ["echo a | xargs echo", 0, "a\n"],
    ["echo \"a b\" | xargs -n 1", 0, "a\nb\n"],
    ["echo \"x y\" | xargs -n 1 foo", 0, "custom\ncustom\n"],
    ["echo a | xargs -d '\\n' echo", 0, "a\n"],
    ["find /d -type f -exec echo {} \\; | sort", 0, "/d/a\n/d/b\n"],
    ["find /d -type f -exec env echo {} \\; | sort", 0, "/d/a\n/d/b\n"],
    ["find /d -type f -exec foo {} +", 0, "custom\n"],
    ["'time' echo a", 0, "a\n"],
    ["timeout 1 sh -c 'echo inner; sleep 2; echo no'; echo rc=$?", 0, "rc=124\n"],
    ["timeout 1 sh -c 'exit 3'; echo rc=$?", 0, "rc=3\n"],
    ["timeout 1 sh -c 'echo ok'; echo rc=$?", 0, "ok\nrc=0\n"],
    ["env sh -c 'echo before; exit 5; echo after'; echo rc=$?", 0, "before\nrc=5\n"],
    ["env sh -c 'exit 5; echo after'; echo rc=$?", 0, "rc=5\n"],
    ["env sh -c 'x=1; exit 5; echo $x'; echo rc=$?", 0, "rc=5\n"],
    ["timeout 1 sh -c 'echo before; exit 5; echo after'; echo rc=$?", 0, "before\nrc=5\n"],
    ["env bash -c 'echo before; exit 5; echo after'; echo rc=$?", 0, "before\nrc=5\n"],
    ["env sh -c 'if true; then exit 7; fi; echo after'; echo rc=$?", 0, "rc=7\n"],
    ["env sh -c 'for i in 1 2; do exit 4; done; echo after'; echo rc=$?", 0, "rc=4\n"],
    ["env sh -c '{ exit 6; }; echo after'; echo rc=$?", 0, "rc=6\n"],
    ["env sh -c 'echo hi > /d/out.txt; exit 5; echo after'; echo rc=$?; cat /d/out.txt", 0, "rc=5\nhi\n"],
    ["env sh -c 'while true; do exit 9; done; echo after'; echo rc=$?", 0, "rc=9\n"],
    ["env sh -c \"env sh -c 'echo deep; exit 5; echo deepafter'\"; echo rc=$?", 0, "deep\nrc=5\n"],
    ["env sh -c 'exit abc; echo after'; echo rc=$?", 0, "rc=2\n"],
    ["env sh -c 'false; exit; echo after'; echo rc=$?", 0, "rc=1\n"],
    ["env sh -c 'command exit 5; echo after'; echo rc=$?", 0, "rc=5\n"],
    ["env sh -c 'builtin exit 5; echo after'; echo rc=$?", 0, "rc=5\n"],
    ["env sh -c '(exit 6); echo after'; echo rc=$?", 0, "after\nrc=0\n"],
    ["env sh -c 'echo $(exit 6); echo after'; echo rc=$?", 0, "\nafter\nrc=0\n"],
    ["env sh -c 'exit 5 | cat; echo after'; echo rc=$?", 0, "after\nrc=0\n"],
    ["(env sh -c 'exit 5; echo no'; echo rc=$?); echo outer=$?", 0, "rc=5\nouter=0\n"],
    ["env sh -c 'return 5; echo after'; echo rc=$?", 0, "after\nrc=0\n"],
    ["env sh -c 'return'; echo rc=$?", 0, "rc=1\n"],
    ["env A=1 sh -c 'echo $A'; echo \"outer=[$A]\"", 0, "1\nouter=[]\n"],
    ["env A=1 sh -c 'true'; echo \"outer=[$A]\"", 0, "outer=[]\n"],
    ["env sh -c 'A=99'; echo \"outer=[$A]\"", 0, "outer=[]\n"],
    ["X=1; env -i sh -c 'echo \"[$X]\"'; echo outer=$X", 0, "[]\nouter=1\n"],
    ["env -i sh -c 'true'; echo \"outer=[$X]\"", 0, "outer=[]\n"],
    ["env A=1 timeout 1 sh -c 'echo $A'; echo \"outer=[$A]\"", 0, "1\nouter=[]\n"],
    ["env A=1 B=2 sh -c 'env B=3 sh -c '\\''echo $A$B'\\'''; echo \"outer=[$A][$B]\"", 0, "13\nouter=[][]\n"],
    ["env sh -c 'set -u; echo $UNSET; echo after'; echo rc=$?", 0, "rc=1\n"],
    ["env sh -c 'echo ${UNSET?boom}; echo after'; echo rc=$?", 0, "rc=1\n"],
    ["env sh -c 'echo a; echo ${UNSET?boom}; echo b'; echo rc=$?", 0, "a\nrc=1\n"],
    ["timeout 1 sh -c 'set -u; echo $UNSET; echo after'; echo rc=$?", 0, "rc=1\n"],
    ["env sh -c ''; echo rc=$?", 0, "rc=0\n"],
    ["for i in 1 2 3; do env sh -c 'echo loop'; done", 0, "loop\nloop\nloop\n"],
    ["find /d -type f -exec sh -c 'echo \"$1\"' _ {} \\; | sort", 0, "/d/a\n/d/b\n"],
    ["export A=0; env A=1 sh -c 'echo $A; A=9'; echo \"outer=$A\"", 0, "1\nouter=0\n"],
    ["export A=0; env -u A sh -c 'echo \"[$A]\"'; echo \"outer=$A\"", 0, "[]\nouter=0\n"],
    ["export A=0; env -i sh -c 'echo \"[$A]\"'; echo \"outer=$A\"", 0, "[]\nouter=0\n"],
    ["export A=0 B=9; env -i B=2 sh -c 'echo \"[$A][$B]\"'; echo \"outer=$A/$B\"", 0, "[][2]\nouter=0/9\n"],
    ["export A=0; env A=1 sh -c 'echo $A; exit 5; echo no'; echo \"rc=$? A=$A\"", 0, "1\nrc=5 A=0\n"],
  ]) compare(s, ex, out, opts);
  compare("timeout 1 foo; echo rc=$?", 0, "rc=126\n", { ...opts, grants: { customCommands: false, hostFs: true, realSleep: true } });
  compare("timeout 1 foo; echo rc=$?", 0, "custom\nrc=7\n", { ...opts, customExit: 7 });
  compare("timeout 1 foo; echo rc=$?", 0, "rc=126\n", { ...opts, customOutcome: "denied" });
  compare("timeout 1 foo; echo rc=$?", 0, "rc=1\n", { ...opts, customOutcome: "failed" });
  compare("timeout 1 echo a", 126, "", { overrides: [{ name: "maxExecDepth", value: 0n }] });
  compare("timeout 1 echo a", 126, "", { overrides: [{ name: "maxCommandCount", value: 1n }] });
  for (const cancelAt of [1, 2]) {
    compare("timeout 1 foo; timeout 1 foo", 124, cancelAt === 1 ? "" : "custom\n", { ...opts, cancelAt });
  }
  compare("timeout 10 sleep 10", 124, "", { ...opts, cancelAt: 1 });
  const longScript = `timeout 1 echo ${"z".repeat(10000)}`;
  compare(longScript, 0, `${"z".repeat(10000)}\n`, { checkDelay: false });
  if (candidate) assert.ok(exec(candidate, longScript, 1n).yields > 10);
});

if (candidate) test("S6b standalone bash/sh, B1 nested targets, B2 custom precedence, and fuzz", () => {
  const b1 = [
    "echo pre; bash -c 'echo a'", "echo pre; sh -c 'echo a'",
    "env eval 'echo hi'", "echo PRE; env eval 'echo hi'", "echo PRE; timeout 1 eval 'echo hi'",
    "echo PRE; env source /d/s.sh", "echo PRE; env . /d/s.sh",
    "echo PRE; echo 'echo hi' | xargs eval", "echo PRE; find /d -type f -exec eval 'echo hi' \\;",
    "env A=1 eval 'echo hi'", "env env eval 'echo hi'", "X=1; env eval 'echo hi'; echo X=$X",
    "CMD=eval; echo PRE; env $CMD 'echo hi'", "echo PRE; timeout 1 /d/s.sh",
    "echo PRE; env /d/s.sh", "echo PRE; env no_such_cmd_s6b", "env a b",
    "! env \"$@\" set -o pipefail; echo $?", "echo PRE; env -u FOO eval 'echo hi'",
    "echo PRE; timeout -k 1 -s TERM 1 eval 'echo hi'", "echo PRE; echo hi | xargs -n 1 eval",
    "echo PRE; find /d -type f -exec echo {} \\; -exec eval 'echo hi' \\;",
    "echo PRE; find /d -type f -exec env eval 'echo hi' \\;",
    "echo PRE; command env eval 'echo hi'", "echo PRE; env compgen -c",
    "echo PRE; 'time' eval 'echo hi'", "echo PRE; env -S 'eval echo hi'",
    "env sh -c 'set -e; false; echo after'", "env A=1 sh -c 'set -e; false; echo no'",
    "echo PRE; env sh -c 'set -e; false'", "echo PRE; env sh -c 'set -e; false; echo after'",
    "echo PRE; timeout 1 sh -c 'set -e; false'", "echo PRE; env bash -c 'set -e; false'",
    "echo ONE; echo TWO; env sh -c 'set -e; false'", "echo PRE; X='set -e; false'; env sh -c \"$X\"",
    "echo PRE; env sh -c 'eval echo hi'", "echo PRE; env sh -c 'eval \"echo hi\"'",
    "echo PRE; env sh -c 'echo inner1; set -e; false'", "echo PRE; env sh -c 'env sh -c \"set -e; false\"'",
    "echo PRE; timeout 1 sh -c 'if'; echo rc=$?", "echo PRE; env sh -c", "echo PRE; env sh",
    "echo PRE; env sh /d/s.sh", "echo PRE; echo hi | xargs sh -c",
    "echo PRE; echo 'set -e; false' | xargs -I {} sh -c '{}'",
    "echo PRE; find /d -type f -exec sh -c '{}' \\;", "echo PRE; 'time' sh -c 'set -e; false'",
    "env A=1 B=2 sh -c 'env B=3 sh -c \"echo $A$B\"'; echo \"outer=[$A][$B]\"",
  ];
  for (const s of b1) {
    for (const fuel of fuels) {
      const { r } = exec(candidate, s, fuel, { files: { "/d/s.sh": "echo sourced\n", "/d/a": "1" } });
      assert.deepEqual([r.exit, r.status, r.out, r.calls, r.err], [2, "completed", "", [], "sh2: unsupported\n"], `${s} @${fuel}`);
    }
  }
  const b2Files = { "/d/s.sh": "echo sourced\n" };
  for (const [cmds, s] of [
    [["source"], "echo PRE; source /d/s.sh"], [["source"], "echo PRE; env source /d/s.sh"],
    [["."], "echo PRE; . /d/s.sh"], [["eval"], "echo PRE; eval 'echo hi'"],
    [["alias"], "echo PRE; alias a=b"],
  ]) {
    for (const fuel of fuels) {
      const { r } = exec(candidate, s, fuel, { customCommands: cmds, files: b2Files });
      assert.deepEqual([r.exit, r.status, r.out, r.calls, r.err], [2, "completed", "", [], "sh2: unsupported\n"], `${cmds}:${s} @${fuel}`);
    }
  }
  for (const [cmds, s, ex, out] of [
    [["echo"], "echo hi", 0, "custom\n"],
    [["env"], "env eval 'echo hi'", 0, "custom\n"],
    [["unset"], "X=1; unset X; echo \"[$X]\"", 0, "[]\n"],
    [["command"], "command echo hi", 0, "hi\n"],
    [["sh"], "sh -c 'echo hi'", 0, "custom\n"],
  ]) compare(s, ex, out, { customCommands: cmds, files: b2Files });
  const grammar = [
    "echo a", "foo", "timeout 1 echo b", "timeout 0.05 sleep 1", "timeout 1 foo",
    "env A=1 echo c", "env -i foo", "env eval 'echo x'", "timeout 1 eval 'echo x'",
    "echo x | xargs echo", "echo y | xargs foo", "echo z | xargs eval",
    "find /d -type f -exec echo {} +", "find /d -type f -exec eval {} \\;",
    "'time' echo t", ";", "&&", "||", "|",
  ];
  let seed = 0x6b6b4321;
  const rng = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296);
  const opts = { files: { "/d/a": "1" }, customOut: "F\n" };
  for (let i = 0; i < 200; i++) {
    let s = "";
    for (let j = 0, n = 1 + Math.floor(rng() * 4); j < n; j++) s += (j ? " " : "") + grammar[Math.floor(rng() * grammar.length)];
    const fuel = fuels[i % fuels.length];
    const cur = exec(candidate, s, fuel, opts).r;
    if (cur.err === "sh2: unsupported\n") assert.deepEqual([cur.exit, cur.status, cur.out, cur.calls], [2, "completed", "", []], s);
    else {
      const base = exec(shipped, s, fuel, opts).r;
      if (cur.err.startsWith("bash: syntax error:") && cur.calls.length === 0 && cur.out === "" && cur.exit === 2) {
        assert.equal(cur.status, "completed", s);
      } else assert.deepEqual(cur, base, `${s} @${fuel}`);
    }
  }
});
