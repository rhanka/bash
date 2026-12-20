// S2c-2 differential tests (shipped vs candidate) and random fuzz for device, host-mount and descriptor
// redirections. Run with SZBC2_CORE pointing to the unbundled private --features bc2 core.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = path => new WebAssembly.Module(readFileSync(path));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];
const UNSUP = "sh2: unsupported\n";

// A host mount at /m backed by a map: stat, read-file and write-file, with every op recorded.
function hostFs(files) {
  const log = [];
  const info = (kind, size) => ({ kind, size: BigInt(size), mode: kind === "file" ? 0o644 : 0o755, mtimeMs: 0n, dev: 1n, ino: 1n });
  const err = (code, path) => ({ tag: "err", val: { code, path } });
  const one = op => {
    const raw = op.val instanceof Uint8Array ? op.val : op.val.path, p = dec(raw).replace(/^\//, "");
    log.push(`${op.tag}:${p}${op.tag === "write-file" ? `:${op.val.offset ?? "-"}:${op.val.truncate}:${dec(op.val.data)}` : ""}`);
    const dir = p === "" || p === "d";
    if (op.tag === "stat" || op.tag === "lstat") {
      if (dir) return { tag: "ok", val: { tag: "info", val: info("directory", 0) } };
      return p in files ? { tag: "ok", val: { tag: "info", val: info("file", files[p].length) } } : err("not-found", raw);
    }
    if (op.tag === "read-file") {
      if (dir) return err("is-directory", raw);
      if (!(p in files)) return err("not-found", raw);
      const off = Number(op.val.offset);
      return { tag: "ok", val: { tag: "data", val: enc(files[p].slice(off, off + op.val.len)) } };
    }
    if (op.tag === "write-file") {
      if (dir) return err("is-directory", raw);
      if (p.startsWith("ro")) return err("permission", raw);
      const old = op.val.truncate ? "" : (files[p] ?? ""), data = dec(op.val.data);
      const off = op.val.offset === undefined ? old.length : Number(op.val.offset);
      files[p] = old.slice(0, off).padEnd(off, "\0") + data + old.slice(off + data.length);
      return { tag: "ok", val: { tag: "none" } };
    }
    return err("io", raw);
  };
  return { log, reply: req => ({ tag: "fs", val: req.val.ops.map(one) }) };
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
  vfs.op({ tag: "mkdir", val: { path: enc("/d"), recursive: true } });
  vfs.op({ tag: "write-file", val: { path: enc("/in"), data: enc("hello\nworld\n"), offset: undefined, truncate: true, mode: undefined, mtimeMs: undefined } });
  vfs.mountHost(enc("/m"), 7); vfs.takeDirty();
  const files = { f: "data\n", "ro": "x\n" }, host = hostFs(files);
  const fiber = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false });
  const calls = [];
  let step = fiber.run(fuel);
  for (let i = 0; i < 100000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") { step = fiber.run(fuel); continue; }
    const { epoch, req } = step.val;
    calls.push(req.tag);
    if (req.tag === "custom-command") fiber.pushCallData(epoch, "stdout", enc("FOO\n"));
    step = fiber.resume(epoch, req.tag === "fs-batch" ? host.reply(req) : { tag: "command-exit", val: 0 });
  }
  assert.equal(step.tag, "done", script);
  const dirty = vfs.takeDirty().map(p => dec(p.path)).sort();
  const vfsFiles = Object.fromEntries(dirty.map(p => {
    const r = vfs.op({ tag: "read-file", val: { path: enc(p), offset: 0n, len: 65536 } });
    return [p, r.tag === "ok" && r.val.tag === "data" ? dec(r.val.val) : r.tag];
  }));
  const out = {
    exit: step.val.exitCode, status: step.val.status, limit: step.val.limitName, calls, host: host.log, files, vfsFiles,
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
    if (allowUnsup && cur.stderr === UNSUP) {
      assert.deepEqual([cur.exit, cur.stdout, cur.calls.length, cur.host.length, Object.keys(cur.vfsFiles).length], [2, "", 0, 0, 0], script);
      unsup = true;
    } else assert.deepEqual(cur, base, `cand @${fuel}: ${script}`);
  }
  return unsup;
}

export const rows = [
  "echo hi > /dev/null; echo $?; echo a > /dev/stdout; echo b > /dev/stderr; cat < /dev/null; echo $?",
  "echo x > /dev/full; echo $?; echo y 2> /dev/null >&2; cat < /dev/zero | wc -c; echo a >/dev/fd/1; echo $?",
  "cat < /dev/stdin <<< hi; cat 0< /dev/stdin <<< ho; echo z 2>/dev/fd/1; echo $?; echo w > /dev/nope; echo $?",
  "cat < /dev/fd/0 <<< q; echo $?; echo a 3>/o >/dev/fd/3; echo $?; cat /o; cat 3</in </dev/fd/3; echo $?; echo b 2>/dev/fd/2",
  "echo a 1>&2; echo b >&2; nosuch 2>&1 | cat; echo c 3>&1 1>&2 2>&3; echo d 2>&1 >/dev/null",
  "echo a >&-; echo $?; echo b 1>&-; echo $?; echo c >&3; echo $?; echo d >&99; echo $?; echo e 2>&1-; echo $?",
  "cat <&0 <<< x; cat 0<&0 <<< y; cat <&- <<< z; echo $?; cat <&x; echo $?; echo f 1>&0; echo $?",
  "echo a >& /a; cat /a; nosuch >&/e; cat /e; echo b 1>&/b; cat /b; echo c 2>&/c; cat /c; echo $?",
  "nosuch &> /e; cat /e; echo a &>> /e; echo b &>>/e; cat /e; echo c &> /d; echo $?; echo d >& /d; echo $?",
  "echo hi > /f; cat <> /f; cat 0<> /new; echo $?; cat /new; echo x 1<>/g; cat /g; echo yy 1<> /g; cat /g; cat <> /d; echo $?",
  "set -C; echo a > /f; echo b > /f; echo $?; echo c >| /f; cat /f; echo d &> /f; echo $?; echo e >> /f; cat /f; echo g >/dev/null; echo $?",
  "set -o noclobber; echo a >& /f; echo b >& /f; echo $?; echo c 1>&/f; echo $?; set +C; echo d > /f; cat /f",
  "echo hi > /m/f; cat /m/f; echo a >> /m/f; cat < /m/f; cat < /m/no; echo $?; cat < /m/d; echo $?",
  "set -C; echo x > /m/f; echo $?; echo y > /m/new; cat /m/new; echo z >| /m/f; cat /m/f; echo w &> /m/f; echo $?",
  "cat <> /m/f; echo a 1<> /m/f; cat /m/f; cat <> /m/none; echo $?; echo b > /m/d; echo $?; echo c > /m/ro; echo $?",
  "echo z &> /m/both; cat /m/both; nosuch 2> /m/err; cat /m/err; nosuch &>> /m/err; cat /m/err; echo k >& /m/k; cat /m/k",
  "for i in 1 2 3; do echo $i >> /m/log; done; cat /m/log; echo a > /m/x | cat; echo $?; v=$(echo in > /m/y; cat /m/y); echo $v",
  "echo a >&3 | cat; echo $?; v=$(echo b >&3; echo c); echo \"$v\" $?; echo d 2>&1 > /m/z | cat; cat /m/z",
  "> /m/bare; cat /m/bare; echo $?; 2>&1; echo $?; x=1 >&-; echo $? $x; 0</dev/null; echo $?; > /dev/null; echo $?",
  "foo > /m/out; cat /m/out; foo >&2; foo 2>&1 >/dev/null | cat; foo < /m/f; foo <> /m/f > /dev/null; echo $?",
  "echo hi > /m/f > /m/g; cat /m/f /m/g; echo a 2>/m/e > /dev/stderr; cat /m/e; echo b > /m/f 1>&2; cat /m/f",
  "if true; then echo a > /m/i; fi; cat /m/i; while false; do :; done > /dev/null; { echo g; } 2>&1; echo $?",
  "if true; then echo x; fi > /dev/null; echo $?; { echo a; } >&2; for i in 1 2; do echo $i; done > /m/f; cat /m/f; { cat; cat; } < /m/f",
  "{ echo a; nosuch; } &> /m/g; cat /m/g; { cat; } <> /in; { cat; } <&0 <<< q; { echo a >&3; } 3>&1; { echo a; } >&-; echo $?",
  "f() { echo in; echo err >&2; }; f 2>&1 >/dev/null | cat; f &> /m/h; cat /m/h; f > /dev/stderr 2>/m/e; cat /m/e",
  "echo a 0<&3", "echo a >&$x", "echo a > $f", "cat 0<&5-", "x=/m/f; echo a > $x", "echo a 0>&4",
  "echo a >&", "echo a &>", "echo a <>", "cat <&", "echo a >|",
];

test("SZ-BC2 S2c-2 device, host-mount and descriptor redirections match on both cores at each fuel", () => {
  let unsup = 0;
  for (const s of rows) unsup += diff(s, [], true);
  // Only dynamic targets reject now that S6a admits fd 0 duplications from descriptors above 2.
  if (candidate) assert.equal(unsup, 3);
});

test("SZ-BC2 S2c-2 limits trip at the same point on both cores", () => {
  const s = "echo a > /m/f; echo b 2>&1 >/dev/null; cat < /m/f; echo c &> /m/g; cat <> /m/g";
  for (const value of [1n, 2n, 3n, 4n, 5n, 6n, 8n]) diff(s, [{ name: "maxCommandCount", value }]);
  for (const value of [0n, 1n, 3n]) diff("echo a 3>&1 4>&1; echo b &> /m/x; cat <> /m/x", [{ name: "maxFileDescriptors", value }]);
  for (const value of [2n, 4n, 8n]) diff("cat < /m/f; cat <> /in", [{ name: "maxInputBytes", value }]);
  diff("echo hi > /m/" + "x".repeat(1025)); diff("echo hi >& " + "x".repeat(1025));
});

test("SZ-BC2 S2c-2 random redirection fuzz matches or rejects before effects", () => {
  let seed = 0x52c2a5a5, ran = 0;
  const rng = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296), pick = a => a[Math.floor(rng() * a.length)];
  const op = () => pick([">", ">>", "<", "2>", "&>", "&>>", "<>", ">|", "1>&", ">&", "2>&", "<&", "0<&", "3>", "3<>", "1<&"]);
  const tgt = o => o.endsWith("&") && rng() < 0.6 ? pick(["1", "2", "3", "-", "0", "1-", "3-", "9"]) : pick(["/a", "/m/f", "/m/n", "/m/d", "/dev/null", "/dev/stdout", "/dev/stderr", "/dev/zero", "/dev/full", "/in", "/d", "/m/ro", "'/m/q'"]);
  const red = () => { const o = op(); return o + " " + tgt(o); };
  for (let i = 0; i < 240; i++) {
    const s = (rng() < 0.2 ? "set -C; " : "") + pick(["echo a", "cat", "foo", "nosuch", "x=$(exit 2)", ""]) + " " + red() + (rng() < 0.5 ? " " + red() : "")
      + (rng() < 0.3 ? " | cat" : "") + "; echo $?; " + pick(["cat /a", "cat /m/f", "cat /m/n", "cat /m/q", ":"]);
    const fuel = fuels[i % 4], cur = candidate ? exec(candidate, s, fuel) : null;
    if (!cur) continue;
    if (cur.stderr === UNSUP) assert.deepEqual([cur.exit, cur.stdout, cur.calls.length, cur.host.length], [2, "", 0, 0], s);
    else { assert.deepEqual(cur, exec(shipped, s, fuels.at(-1)), `${s} @${fuel}`); ran++; }
  }
  if (candidate) assert.ok(ran > 180, String(ran));
});

test("SZ-BC2 S2c-2 recorded just-bash snapshot replays on both cores at every fuel", () => {
  const [c, snap] = ["case", "snap"].map(k => JSON.parse(readFileSync(new URL(`./cases/szbc2-s2c2/s2c2.${k}.json`, import.meta.url))));
  c.steps.forEach((step, k) => {
    assert.equal(diff(step.script), false, step.script);
    for (const mod of candidate ? [shipped, candidate] : [shipped]) {
      const r = exec(mod, step.script, 1n);
      assert.deepEqual([r.exit, r.stdout, r.stderr], [snap.steps[k].exitCode, snap.steps[k].stdout, snap.steps[k].stderr], step.script);
    }
  });
});
