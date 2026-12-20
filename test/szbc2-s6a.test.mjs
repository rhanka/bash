// SZ-BC2 S6a differential tests: shared FD scheduling, pending-effect yields (fuel 1 + host delays),
// pipeline/substitution FD lifetimes and unwind leak checks, shipped vs candidate at fuels 1/7/4096/max.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = p => new WebAssembly.Module(readFileSync(p));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];

function exec(mod, script, fuel, opts = {}) {
  const { overrides = [], files = {}, failOpen, failWrite, cancelAt = 0, checkDelay = false } = opts;
  let engine;
  const hooks = internal({ onEngine: e => { engine = e; } });
  hooks.kernel.module = mod; new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1000000n); vfs.mountHost(enc("/m"), 1);
  const store = new Map(Object.entries(files).map(([k, v]) => [k, v instanceof Uint8Array ? new Uint8Array(v) : enc(v)]));
  const shell = engine.Shell.create(vfs, { limits: { profile: "contain", overrides }, grants: { customCommands: true, hostFs: true }, customCommands: ["foo"], env: [], defaultLayout: false, trace: false, coverage: false });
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
      if (mod === candidate && req.tag === "custom-command") assert.throws(() => fiber.resume(epoch, { tag: "completed" }), { code: "bad-state" });
    }
    if (cancelAt === calls.length) { step = { tag: "done", val: fiber.cancel("aborted") }; break; }
    if (req.tag === "custom-command") {
      fiber.pushCallData(epoch, "stdout", req.val.inputLen > 0n ? fiber.readCallInput(epoch, 0, 65536) : enc("custom\n"));
      step = fiber.resume(epoch, { tag: "command-exit", val: 0 });
    } else {
      const val = req.val.ops.map(op => {
        const p = dec(op.tag === "stat" || op.tag === "lstat" ? op.val : op.val.path);
        const err = code => ({ tag: "err", val: { code, path: enc(p) } });
        if (op.tag === "stat" || op.tag === "lstat") { const d = store.get(p); return d ? { tag: "ok", val: { tag: "info", val: { kind: "file", size: BigInt(d.length), mode: 0o644, mtimeMs: 0n, dev: 1n, ino: 1n } } } : err("not-found"); }
        if (op.tag === "read-file") { const d = store.get(p); if (!d) return err("not-found"); const a = Math.min(Number(op.val.offset), d.length); return { tag: "ok", val: { tag: "data", val: d.subarray(a, Math.min(a + op.val.len, d.length)) } }; }
        if (op.tag === "write-file") {
          if (failOpen === p) return err("read-only"); if (failWrite === p && op.val.data.length > 0) return err("io");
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
  const host = Object.fromEntries([...store.entries()].sort().map(([k, v]) => [k, v.length <= 256 ? dec(v) : `len:${v.length}`]));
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

test("S6a host read/write redirections, flushes, delays and cancel match on both cores", () => {
  const base = { files: { "/in": "hello\n", "/a": "123\n" }, failOpen: "/ro", failWrite: "/wf", checkDelay: true };
  for (const [s, st, out] of [
    ["cat < /m/in > /m/out; cat /m/out", 0, "hello\n"], ["{ echo a; echo b; } > /m/out; echo c >> /m/out; cat /m/out", 0, "a\nb\nc\n"],
    ["echo pipe > /m/out | cat /m/out", 0, "pipe\n"], ["( echo flush; exit 3 ) > /m/out; echo $?", 0, "3\n"],
    ["echo flush > /m/out; exit 3", 3, ""], ["echo a > /m/out 2> /m/out; cat /m/out", 0, "a\n"],
    ["foo < /m/in > /m/out; cat /m/out", 0, "hello\n"], ["v=$(cat < /m/in); echo \"[$v]\"", 0, "[hello]\n"],
    ["echo a > /m/ro; echo $?; echo a > /m/wf; echo $?; echo a > /m/wf 2> /m/wf; echo $?; cat < /m/missing; echo $?", 0, "1\n1\n1\n1\n"],
  ]) compare(s, st, out, base);
  for (const cancelAt of [1, 3]) compare("cat < /m/in > /m/out", 124, "", { ...base, cancelAt });
  const big = new Uint8Array(270000).fill(97);
  compare("wc -c < /m/big", 0, "270000\n", { files: { "/big": big }, checkDelay: true });
  compare("cat < /m/mid > /m/out; wc -c < /m/out", 0, "70000\n", { files: { "/mid": new Uint8Array(70000).fill(98) }, checkDelay: true });
  if (candidate) assert.ok(exec(candidate, "wc -c < /m/big", 1n, { files: { "/big": big } }).yields > 10);
});

test("S6a dup/move/close, pipe transfer, substitution capture and unwinds match on both cores", () => {
  const base = { files: { "/in": "hi\n" }, checkDelay: true };
  for (const [s, st, out] of [
    ["echo a 1>&2; echo b 2>&1; echo c 1>&- 2>&-; echo $?; echo a 2>&1 1>&-; echo $?; echo a 1>&- 2>&1; echo $?", 0, "b\n1\nbash: echo: write error: Bad file descriptor\n1\n1\n"],
    ["{ echo hi >&3; } 3>&1; echo ok 3>&1 4>&3 4>&-; echo x 1>&9; echo $?; { cat; } 3<<< hello 0<&3; { cat; } 3<<< moved 0<&3-", 0, "hi\nok\n1\nhello\nmoved\n"],
    ["( echo a; exit 4 ) > /f; echo $? \"$(cat /f)\"; { echo b > /f; exit 3; } | cat; echo $? \"$(cat /f)\"; { ( echo a > /g; exit 2 ) | cat; } > /f; echo $? \"$(cat /f)\" \"$(cat /g)\"", 0, "4 a\n0 b\n0  a\n"],
    ["readonly r=1; ( { r=2; } 2> /m/err ) | cat; echo $? \"$(cat /m/err)\"; f() { echo $1; return 2; }; f hi > /m/out; echo $? \"$(cat /m/out)\"; f a | :; echo $?; s=$(printf '%0*d' 1200 0 | cat); echo ${#s}", 0, "0 bash: r: readonly variable\n2 hi\n0\n1200\n"],
  ]) compare(s, st, out, base);
  compare("echo hi 3>&1 4>&3", 126, "", { overrides: [{ name: "maxFileDescriptors", value: 1n }] });
  compare("echo hi 3>&1 4>&3-", 0, "hi\n", { overrides: [{ name: "maxFileDescriptors", value: 1n }] });
  compare("echo \"$(echo \"$(echo deep)\")\"", 126, "", { overrides: [{ name: "maxSubstitutionDepth", value: 1n }] });
  compare("x=\"$(printf 'abcdef')\"; echo $x", 126, "", { overrides: [{ name: "maxStringLength", value: 4n }] });
});

if (candidate) test("S6a unmodelled redirect targets reject before effects and fuzz matches shipped", () => {
  // S2c-2 admits literal /dev, >&file (incl. >&""), &>, >| and <>; dynamic targets and redirected decl still reject.
  for (const s of ["echo a; f=/m/x; echo hi > \"$f\"", "readonly r=1 2>&- r=2"])
    for (const fuel of [1n, 4096n, fuels.at(-1)]) {
      const { r } = exec(candidate, s, fuel, { files: { "/in": "x\n" } });
      assert.deepEqual([r.exit, r.status, r.out, r.calls, r.err, r.dirty], [2, "completed", "", [], "sh2: unsupported\n", 0], s);
    }
  const grammar = ["echo a", "echo b > /m/out", "echo c >> /m/out", "cat < /m/in", "cat /m/out", "echo d 1>&2", "echo e 2>&1", "echo f 1>&- 2>&-", "echo g 1>&9", "{ echo h; } > /m/out", "( echo i; exit 2 ) > /f", "v=$(cat < /m/in)", "v=$(echo k > /m/out; cat /m/out)", "readonly r=1", "r=2", "true < /m/in", "cat", "foo", "echo z 3>&1 4>&3 4>&-", "{ cat; } 3<<< hi 0<&3", ";", ";", "|", "|", "&&", "||"];
  let seed = 0x6a6a1234;
  const rng = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296);
  const opts = { files: { "/in": "seed\n" } };
  for (let i = 0; i < 400; i++) {
    let s = "";
    for (let j = 0, n = 2 + Math.floor(rng() * 6); j < n; j++) s += (j ? " " : "") + grammar[Math.floor(rng() * grammar.length)];
    const cur = exec(candidate, s, fuels[i % fuels.length], opts).r;
    if (cur.err === "sh2: unsupported\n") assert.deepEqual([cur.exit, cur.status, cur.out, cur.calls, cur.dirty], [2, "completed", "", [], 0], s);
    else {
      const base = exec(shipped, s, fuels[i % fuels.length], opts).r;
      // S4c reports root syntax errors pre-effect before running earlier statements.
      if (cur.err.startsWith("bash: syntax error:") && cur.calls.length === 0 && cur.dirty === 0 && cur.out === "" && cur.exit === 2) {
        assert.equal(cur.status, "completed", s);
      } else assert.deepEqual(cur, base, `${s} @${fuels[i % fuels.length]}`);
    }
  }
});
