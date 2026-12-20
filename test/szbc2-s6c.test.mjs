// SZ-BC2 S6c differential tests: traps (EXIT/ERR), errexit semantics in all contexts,
// scope restoration on unwind, forced yields at pending effects, shipped vs candidate at fuels 1/7/4096/max.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = p => new WebAssembly.Module(readFileSync(p));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];

function exec(mod, script, fuel, opts = {}) {
  const { overrides = [], files = {}, cancelAt = 0, checkDelay = false } = opts;
  let engine;
  const hooks = internal({ onEngine: e => { engine = e; } });
  hooks.kernel.module = mod; new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1000000n); vfs.mountHost(enc("/m"), 1);
  const store = new Map(Object.entries(files).map(([k, v]) => [k, v instanceof Uint8Array ? new Uint8Array(v) : enc(v)]));
  const shell = engine.Shell.create(vfs, {
    limits: { profile: "contain", overrides },
    grants: { customCommands: true, hostFs: true },
    customCommands: ["foo"], env: [], defaultLayout: false, trace: true, coverage: true,
  });
  const fiber = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false });
  const calls = [];
  let step = fiber.run(fuel), yields = 0;
  for (let i = 0; i < 40000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") { yields++; step = fiber.run(fuel); continue; }
    assert.equal(step.tag, "host-call");
    const { epoch, req } = step.val;
    calls.push(req.tag === "fs-batch" ? `fs:${req.val.ops.map(o => o.tag).join("+")}` : req.tag);
    if (checkDelay) {
      assert.equal(fiber.run(fuel).tag, "out-of-fuel");
      assert.throws(() => fiber.resume(epoch - 1n, { tag: "completed" }), { code: "stale-epoch" });
    }
    if (cancelAt === calls.length) { step = { tag: "done", val: fiber.cancel("aborted") }; break; }
    if (req.tag === "custom-command") {
      fiber.pushCallData(epoch, "stdout", enc("custom\n"));
      step = fiber.resume(epoch, { tag: "command-exit", val: 0 });
    } else {
      const val = req.val.ops.map(op => {
        const p = dec(op.tag === "stat" || op.tag === "lstat" ? op.val : op.val.path);
        const err = code => ({ tag: "err", val: { code, path: enc(p) } });
        if (op.tag === "stat" || op.tag === "lstat") { const d = store.get(p); return d ? { tag: "ok", val: { tag: "info", val: { kind: "file", size: BigInt(d.length), mode: 0o644, mtimeMs: 0n, dev: 1n, ino: 1n } } } : err("not-found"); }
        if (op.tag === "read-file") { const d = store.get(p); if (!d) return err("not-found"); const a = Math.min(Number(op.val.offset), d.length); return { tag: "ok", val: { tag: "data", val: d.subarray(a, Math.min(a + op.val.len, d.length)) } }; }
        if (op.tag === "write-file") {
          let cur = op.val.truncate ? new Uint8Array(0) : (store.get(p) ?? new Uint8Array(0));
          const at = op.val.offset === undefined ? cur.length : Number(op.val.offset);
          const next = new Uint8Array(Math.max(cur.length, at + op.val.data.length)); next.set(cur); next.set(op.val.data, at); store.set(p, next);
          return { tag: "ok", val: { tag: "none" } };
        }
        return err("not-found");
      });
      step = fiber.resume(epoch, { tag: "fs", val });
    }
    if (checkDelay) assert.throws(() => fiber.resume(epoch, { tag: "completed" }), { code: step.tag === "done" ? "bad-state" : "stale-epoch" });
  }
  assert.equal(step.tag, "done", script);
  const host = Object.fromEntries([...store.entries()].sort().map(([k, v]) => [k, dec(v)]));
  const r = { exit: step.val.exitCode, status: step.val.status, calls, dirty: vfs.takeDirty().length, host, env: step.val.env.map(v => `${dec(v.name)}=${dec(v.value)}`), out: dec(fiber.takeStdout(65536)), err: dec(fiber.takeStderr(65536)) };
  fiber[Symbol.dispose]?.(); vfs[Symbol.dispose]?.();
  return { r, yields };
}

function compare(script, status, stdout, opts = {}) {
  const want = exec(shipped, script, fuels.at(-1), opts).r;
  assert.equal(want.exit, status, script);
  if (stdout !== undefined) assert.equal(want.out, stdout, script);
  for (const fuel of fuels) {
    assert.deepEqual(exec(shipped, script, fuel, opts).r, want, `shipped ${script} @${fuel}`);
    if (candidate) assert.deepEqual(exec(candidate, script, fuel, opts).r, want, `candidate ${script} @${fuel}`);
  }
}

test("S6c traps, errexit and host-effect yields match shipped at all fuels", () => {
  const base = { files: { "/in": "hi\n" }, checkDelay: true };
  for (const [s, st, out] of [
    ["trap 'echo bye:$?' EXIT; false", 1, "bye:1\n"],
    ["trap 'echo bye:$?; exit 9; echo nope' EXIT; exit 3", 9, "bye:3\n"],
    ["trap 'trap \"echo twice\" EXIT; echo once' EXIT; exit 0", 0, "once\n"],
    ["trap 'foo > /m/out; cat /m/out' EXIT; false", 1, "custom\n"],
    ["trap 'echo err:$?' ERR; foo; false; echo after:$?", 0, "custom\nerr:1\nafter:1\n"],
    ["set -e; trap 'foo; echo bye:$?' EXIT; false; echo no", 1, "custom\nbye:0\n"],
    ["set -e; trap 'echo err:$?' ERR; trap 'echo bye:$?' EXIT; false; echo no", 1, "err:1\nbye:1\n"],
    ["set -e; false && foo; echo ok", 0, "ok\n"],
    ["set -e; true && false; foo", 1, ""],
    ["set -e; false || foo; echo ok", 0, "custom\nok\n"],
    ["set -e; f(){ false; echo in; }; if f; then foo; fi; echo after", 0, "in\ncustom\nafter\n"],
    ["set -e; (false; foo) || echo caught", 0, "caught\n"],
    ["set -e; x=$(foo; false; echo no); echo no", 1, ""],
    ["x=$(set -e; foo; false; echo no); echo \"[$x]:$?\"", 0, "[custom]:1\n"],
    ["cleanup(){ echo clean:$?; }; trap cleanup EXIT; foo; exit 4", 4, "custom\nclean:4\n"],
    ["f(){ trap 'echo ret; return 5' ERR; false; echo no; }; f; echo s:$?", 0, "ret\ns:5\n"],
    ["(trap 'echo T' EXIT; echo B) >/m/sub; cat /m/sub", 0, "B\nT\n"],
    ["{ trap 'echo T' EXIT; echo B; } | cat", 0, "B\nT\n"],
    ["{ trap 'echo T' EXIT; echo B; } >/m/stg; cat /m/stg", 0, "B\nT\n"],
    ["cap=$(trap 'echo cap' EXIT; echo body); echo \"cap:$cap\"", 0, "cap:body\ncap\n"],
    ["readonly R=1; trap 'echo ro:$?' EXIT; R=2; echo no", 1, "ro:1\n"],
  ]) compare(s, st, out, base);
  compare("trap 'echo LEAK' EXIT; foo; while :; do :; done", 124, "", { ...base, cancelAt: 1 });
  compare("trap 'echo LEAK' EXIT; while :; do :; done", 126, "", { overrides: [{ name: "maxLoopIterations", value: 10n }] });
});

if (candidate) test("S6c unparsable trap diagnostics with prior effects match shipped or reject pre-effect", () => {
  for (const s of [
    "echo pre; foo; trap 'fi' EXIT; echo top",
    "echo pre; foo; trap 'done' ERR; false; echo after:$?",
    "echo pre; foo; trap 'if then' EXIT; exit 7",
    "echo pre; foo; trap 'if true; then }; fi' EXIT; exit 7",
    "echo pre; foo; trap 'if true; ;' EXIT; exit 7",
    "echo pre; foo; trap 'echo > )' EXIT; exit 7",
    "echo pre; foo; trap 'for )' EXIT; exit 7",
    "echo pre; foo; trap 'echo \"unterm' EXIT; echo top",
    "echo pre; foo; trap \"echo 'unterm\" EXIT; echo top",
    "echo pre; foo; trap 'echo \"unterm' ERR; false; echo after:$?",
    "echo pre; foo; trap 'echo bye' EXIT; trap 'echo \"unterm' ERR; false; echo after",
    "echo pre; (foo; trap 'echo \"unterm' EXIT; echo sub); echo after:$?",
    "echo pre; x=$(foo; trap 'echo \"unterm' EXIT; echo cap); echo \"[$x]:$?\"",
    "echo pre; { foo; trap 'echo \"unterm' EXIT; echo pipe; } | cat; echo after:$?",
    "echo pre; x=$(foo; trap 'fi' EXIT; echo cap); echo \"[$x]:$?\"",
    "x=`trap 'echo ok' EXIT; echo cap`; echo \"[$x]:$?\"",
    "cat <(trap 'echo ok' EXIT; echo cap)",
    "x=$(echo outer $(trap 'echo ok' EXIT; echo inner)); echo \"[$x]:$?\"",
  ]) {
    const want = exec(shipped, s, fuels.at(-1)).r;
    for (const fuel of fuels) {
      assert.deepEqual(exec(candidate, s, fuel).r, want, `candidate ${s} @${fuel}`);
    }
  }
  for (const s of [
    "echo pre; foo; trap 'echo )' EXIT; echo top",
    "echo pre; foo; trap 'echo a; }' EXIT; echo top",
    "echo pre; foo; trap 'echo a; )' EXIT; echo top",
    "echo pre; foo; trap 'echo )' ERR; false; echo after:$?",
    "echo pre; foo; trap 'echo )' 0; echo top",
    "echo pre; foo; trap 'echo )' INT; echo top",
    "echo pre; foo; trap -- 'echo )' EXIT; echo top",
    "echo pre; foo; trap \"echo )\" EXIT; echo top",
    "echo pre; foo; trap 'trap \"echo )\" EXIT' EXIT; echo top",
    "echo pre; x=$(foo; trap 'echo )' EXIT; echo cap); echo \"[$x]:$?\"",
    "x=$(trap 'echo hi; echo )' EXIT; echo cap); echo \"[$x]:$?\"",
    "x=`trap 'echo hi; echo )' EXIT; echo cap`; echo \"[$x]:$?\"",
    "cat <(trap 'echo hi; echo )' EXIT; echo cap)",
    "x=$(cat <(trap 'echo hi; echo )' EXIT; echo cap)); echo \"[$x]:$?\"",
    "x=$(trap 'echo hi; echo )' INT; echo cap); echo \"[$x]:$?\"",
    "x=$(trap 'trap \"echo inner; echo )\" EXIT; echo outer' EXIT; echo cap); echo \"[$x]:$?\"",
    "x=$(trap 'echo hi > /m/f; echo )' EXIT; echo cap); echo \"[$x]:$?\"",
  ]) {
    for (const fuel of fuels) {
      const { r } = exec(candidate, s, fuel);
      assert.deepEqual([r.exit, r.status, r.out, r.calls, r.err, r.dirty], [2, "completed", "", [], "sh2: unsupported\n", 0], `${s} @${fuel}`);
    }
  }
});

if (candidate) test("S6c unmodelled trap actions reject pre-effect and trap/errexit fuzz matches shipped", () => {
  for (const s of [
    "echo pre; cmd='echo hi'; trap \"$cmd\" EXIT",
    "echo pre; trap 'eval echo x' EXIT",
    "echo pre; trap \"sh -c 'echo x'\" EXIT",
    "echo pre; f=-p; trap $f EXIT",
    "echo pre; set -ex; echo ok",
  ]) {
    for (const fuel of [1n, 4096n, fuels.at(-1)]) {
      const { r } = exec(candidate, s, fuel, { files: { "/in": "x\n" } });
      assert.deepEqual([r.exit, r.status, r.out, r.calls, r.err, r.dirty], [2, "completed", "", [], "sh2: unsupported\n", 0], s);
    }
  }
  const grammar = ["true", "false", "echo a", "foo", "set -e", "set +e", "set -o pipefail", "set +o pipefail", "trap 'echo E' ERR", "trap '' ERR", "trap - ERR", "if false; then echo x; fi", "if true; then false; fi", "while false; do true; done", "{ false; }", "( false; echo no )", "! true", "! false", "false && echo no", "false || echo ok", "true && false", "false | true", "true | false", ";", ";", ";"];
  let seed = 0x6c6c1337;
  const rng = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296);
  for (let i = 0; i < 300; i++) {
    let s = "trap 'echo X:$?' EXIT; ";
    for (let j = 0, n = 1 + Math.floor(rng() * 5); j < n; j++) s += (j ? " " : "") + grammar[Math.floor(rng() * grammar.length)];
    const cur = exec(candidate, s, fuels[i % fuels.length], { files: { "/in": "seed\n" } }).r;
    if (cur.err === "sh2: unsupported\n") {
      assert.deepEqual([cur.exit, cur.status, cur.out, cur.calls, cur.dirty], [2, "completed", "", [], 0], s);
    } else {
      const base = exec(shipped, s, fuels[i % fuels.length], { files: { "/in": "seed\n" } }).r;
      if (cur.err.startsWith("bash: syntax error:") && cur.calls.length === 0 && cur.dirty === 0 && cur.out === "" && cur.exit === 2) {
        assert.equal(cur.status, "completed", s);
      } else assert.deepEqual(cur, base, `${s} @${fuels[i % fuels.length]}`);
    }
  }
});
