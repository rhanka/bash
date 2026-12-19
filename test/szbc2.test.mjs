// Run with SZBC2_CORE pointing to the unbundled private --features bc2 core.
// The shipped release always runs, including when the private build is absent.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = path => new WebAssembly.Module(readFileSync(path));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];

function spawn(module, script, overrides = []) {
  let engine;
  const hooks = internal({ onEngine: e => { engine = e; } });
  hooks.kernel.module = module;
  new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1000000n);
  const shell = engine.Shell.create(vfs, {
    limits: { profile: "contain", overrides }, grants: { customCommands: true, hostFs: true },
    customCommands: ["foo"], env: [], defaultLayout: false, trace: true, coverage: true,
  });
  const fiber = engine.Fiber.spawn(shell, undefined, {
    script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false,
  });
  return { fiber, vfs };
}

function run(module, script, fuel, cancelAt, overrides) {
  const { fiber, vfs } = spawn(module, script, overrides);
  const calls = [];
  const reply = { tag: "command-exit", val: 4 };
  let step = fiber.run(fuel);
  for (let i = 0; i < 10000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") {
      step = fiber.run(fuel);
      continue;
    }
    assert.equal(step.tag, "host-call");
    const { epoch, req } = step.val;
    assert.equal(req.tag, "custom-command");
    calls.push(step.val);
    assert.equal(epoch, BigInt(calls.length));
    assert.equal(fiber.run(fuel).tag, "out-of-fuel");
    assert.throws(() => fiber.resume(epoch - 1n, reply), { code: "stale-epoch" });
    assert.throws(() => fiber.resume(epoch, { tag: "completed" }), { code: "bad-state" });
    fiber.pushCallData(epoch, "stdout", enc("kept"));
    if (cancelAt === calls.length) {
      step = { tag: "done", val: fiber.cancel("aborted") };
    } else {
      step = fiber.resume(epoch, reply);
      if (script === "foo" && fuel >= 4096n) assert.equal(step.tag, "done");
    }
    const code = step.tag === "done" ? "bad-state" : "stale-epoch";
    assert.throws(() => fiber.resume(epoch, reply), { code });
  }
  assert.equal(step.tag, "done");
  assert.deepEqual(fiber.run(1n), step);
  return {
    result: step.val, calls, dirty: vfs.takeDirty(),
    out: fiber.takeStdout(131072), err: fiber.takeStderr(65536),
    trace: fiber.takeTrace(1024), coverage: fiber.takeCoverage(4096),
  };
}

function compare(script, status, stdout, cancelAt, overrides) {
  const expected = run(shipped, script, fuels.at(-1), cancelAt, overrides);
  assert.equal(expected.result.exitCode, status);
  assert.equal(dec(expected.out), stdout);
  for (const fuel of fuels) {
    assert.deepEqual(run(shipped, script, fuel, cancelAt, overrides), expected);
    if (candidate) assert.deepEqual(run(candidate, script, fuel, cancelAt, overrides), expected);
  }
  return expected;
}

test("SZ-BC2 S0 preflight completes before the first call", () => {
  for (const script of ["", " \n\t"]) compare(script, 0, "");
  for (const script of ["if", "foo; ("]) {
    const r = compare(script, 2, "");
    assert.match(dec(r.err), /syntax error/);
    assert.equal(r.calls.length, 0);
  }
});

test("SZ-BC2 S0 pending run preserves single and chained epochs through resume and cancel", () => {
  compare("foo", 4, "kept");
  compare("foo\nfoo", 4, "keptkept");
  for (const n of [1, 2]) compare("foo; foo", 124, "kept".repeat(n), n);
});

test("SZ-BC2 command count is checked before dispatch", () => {
  for (const value of [1n, 2n, 3n]) {
    const limit = [{ name: "maxCommandCount", value }];
    const r = compare("foo; foo", value === 1n ? 126 : 4, value === 1n ? "kept" : "keptkept", undefined, limit);
    assert.equal(r.calls.length, value === 1n ? 1 : 2);
    if (value === 1n) assert.equal(r.result.limitName, "maxCommandCount");
  }
});

if (candidate) test("SZ-BC2 selects a single engine and rejects unsupported input before effects", () => {
  const { fiber } = spawn(candidate, "foo");
  assert.equal(fiber.run(0n).tag, "out-of-fuel");
  const r = run(candidate, "foo; case x in x) foo;; esac", 1n);
  assert.equal(r.calls.length, 0);
  assert.equal(r.result.exitCode, 2);
  assert.equal(dec(r.err), "sh2: unsupported\n");
  for (const script of ["foo; echo *", "foo; echo " + "x".repeat(4096) + "; echo *",
    "foo; x=1 echo", "foo; echo $@", "foo; for x; do echo; done", "foo; echo a &&", "foo; if true; then echo; fi > o"]) {
    const step = run(candidate, script, 1n);
    assert.equal(step.result.exitCode, 2);
    assert.equal(step.calls.length, 0);
    assert.equal(dec(step.err), "sh2: unsupported\n");
  }
});

test("SZ-BC2 S1b uses command services without replaying a start", () => {
  compare("echo hi", 0, "hi\n");
  compare("echo a b c", 0, "a b c\n");
  compare("echo one; echo two", 0, "one\ntwo\n");
  compare("foo arg; echo again", 0, "keptagain\n");
  compare("echo before; foo", 4, "before\nkept");
  compare("echo hello; (", 2, "");
  compare("echo " + "x".repeat(300), 0, "x".repeat(300) + "\n");
  compare("foo; echo " + "x".repeat(65536), 0, "kept" + "x".repeat(65536) + "\n");
  compare("echo '" + "a b;".repeat(1000) + "'", 0, "a b;".repeat(1000) + "\n");
  compare("# " + "c".repeat(4096) + "\n  echo ok", 0, "ok\n");
  compare("echo 'a\n  b'", 0, "a\n  b\n");
  compare("echo a b c d e f g", 0, "a b c d e f g\n");
  compare("echo a b c d e f g h", 0, "a b c d e f g h\n");
  compare("foo; foo; foo; foo; foo", 4, "kept".repeat(5));
  for (const s of ["foo; echo a b c d e f g h; (", "foo; echo " + "x".repeat(4096) + "; (", "foo; echo '" + "x".repeat(4096), "foo; echo a b c d e f g h; ;", "foo; echo a b c d e f g h; if"]) {
    assert.equal(compare(s, 2, "").calls.length, 0);
  }
  for (const d of [-1n, 0n, 1n]) {
    compare("echo hello", d < 0 ? 126 : 0, d < 0 ? "" : "hello\n", undefined, [{ name: "maxSourceBytes", value: 10n + d }]);
    compare("echo hello", d < 0 ? 126 : 0, d < 0 ? "" : "hello\n", undefined, [{ name: "maxStringLength", value: 5n + d }]);
    compare("echo foo bar", d < 0 ? 126 : 0, d < 0 ? "" : "foo bar\n", undefined, [{ name: "maxArrayElements", value: 2n + d }]);
  }
  for (const value of [2n, 3n, 4n]) {
    const r = compare("echo hi", value < 3n ? 126 : 0, value < 3n ? "hi" : "hi\n",
      undefined, [{ name: "maxOutputSize", value }]);
    if (value < 3n) assert.equal(r.result.limitName, "maxOutputSize");
  }
});

function mounted(module, fuel, cancel) {
  const { fiber, vfs } = spawn(module, "cat /m/data");
  vfs.mountHost(enc("/m"), 7);
  const bytes = new Uint8Array(513).fill(97);
  const info = { kind: "file", size: 513n, mode: 0o644, mtimeMs: 0n, dev: 1n, ino: 1n };
  const requests = [];
  let step = fiber.run(fuel);
  for (let n = 0; n < 500 && step.tag !== "done"; n++) {
    if (step.tag === "out-of-fuel") {
      step = fiber.run(fuel);
      continue;
    }
    const { epoch, req } = step.val;
    requests.push(step.val);
    assert.equal(epoch, BigInt(requests.length));
    assert.equal(req.tag, "fs-batch");
    assert.equal(req.val.mountId, 7);
    assert.equal(fiber.run(fuel).tag, "out-of-fuel");
    if (cancel && epoch === 2n) {
      step = { tag: "done", val: fiber.cancel("aborted") };
      assert.throws(() => fiber.resume(epoch, { tag: "denied" }), { code: "bad-state" });
      break;
    }
    if (module === candidate) {
      assert.throws(() => fiber.resume(epoch, { tag: "command-exit", val: 0 }), { code: "bad-state" });
    }
    const replies = req.val.ops.map(({ tag, val }) => {
      if (tag === "stat") return { tag: "ok", val: { tag: "info", val: info } };
      assert.equal(tag, "read-file");
      const offset = Number(val.offset);
      return { tag: "ok", val: { tag: "data", val: bytes.slice(offset, offset + val.len) } };
    });
    step = fiber.resume(epoch, { tag: "fs", val: replies });
  }
  assert.equal(step.tag, "done");
  assert.equal(step.val.exitCode, cancel ? 124 : 0);
  assert.equal(requests.length, cancel ? 2 : 3);
  const output = fiber.takeStdout(1024);
  assert.deepEqual(output, bytes.slice(0, cancel ? 256 : 513));
  return { requests, step, output, err: fiber.takeStderr(4096), changes: vfs.takeDirty(),
    trace: fiber.takeTrace(1024), coverage: fiber.takeCoverage(4096) };
}

test("SZ-BC2 S1b mounted cat preserves ordered reads and cancellation at the second request", () => {
  for (const cancel of [false, true]) {
    const expected = mounted(shipped, fuels.at(-1), cancel);
    for (const fuel of fuels) {
      assert.deepEqual(mounted(shipped, fuel, cancel), expected);
      if (candidate) assert.deepEqual(mounted(candidate, fuel, cancel), expected);
    }
  }
});

test("SZ-BC2 native command snapshots agree on both cores at each fuel", async () => {
  const { evaluateCase } = await import("../harness/parity/replay.mjs");
  const { loadCases } = await import("../harness/parity/validate.mjs");
  const { default: adapter } = await import("../harness/parity/sentropic-adapter.mjs");
  const { fileURLToPath } = await import("node:url");
  const dir = fileURLToPath(new URL("./cases/szbc2", import.meta.url));
  const { cases, invalid } = loadCases(dir);
  assert.deepEqual(invalid, []);
  assert.ok(cases.length);
  for (const module of [shipped, candidate].filter(Boolean)) {
    for (const fuel of fuels) {
      const create = init => {
        const hooks = internal({ onEngine({ Fiber }) {
          const run = Fiber.prototype.run;
          Fiber.prototype.run = function (n) { return run.call(this, n === 0n ? n : fuel); };
        } });
        hooks.kernel.module = module;
        return adapter.create({ ...init, engine: { ...init.engine, [INTERNAL]: hooks } });
      };
      for (const entry of cases) {
        const result = await evaluateCase({ adapter: { ...adapter, create }, entry, snapshotsDir: dir });
        assert.equal(result.status, "passed", result.message);
      }
    }
  }
});

if (candidate) test("SZ-BC2 S1b polls native commands with long and short stdin lines", () => {
  const block = 1 << 20;
  for (const length of [65536, 16 * block]) for (const line of ["a", "a\n"]) {
    const input = enc(line.repeat(length / line.length));
    for (const script of ["cat", "echo hi"]) {
      const expected = script === "cat" ? input : enc("hi\n");
      let base;
      for (const module of [shipped, candidate]) for (const fuel of fuels) {
        const { fiber } = spawn(module, script, [
          { name: "maxOutputSize", value: 33554432n },
          { name: "maxWorkUnits", value: 100000000n },
        ]);
        for (let i = 0; i < length; i += block) {
          fiber.writeStdin(input.subarray(i, i + block), i + block >= length);
        }
        let step = fiber.run(fuel);
        for (let i = 0; i < 100000 && step.tag === "out-of-fuel"; i++) step = fiber.run(fuel);
        assert.equal(step.tag, "done");
        assert.equal(step.val.exitCode, 0);
        base ??= step.val;
        assert.deepEqual(step.val, base);
        let offset = 0;
        for (;;) {
          const part = fiber.takeStdout(block);
          if (!part.length) break;
          assert.deepEqual(part, expected.subarray(offset, offset + part.length));
          offset += part.length;
        }
        assert.equal(offset, expected.length);
        assert.equal(fiber.takeStderr(block).length, 0);
      }
    }
  }
});

test("SZ-BC2 S2a-2 words, lists, branches and loops match on both cores", () => {
  compare("x='a  b'; echo \"$x\" \"${x}c\" \"${x}\" $? a$#", 0, "a  b a  bc a  b 0 a0\n");
  compare('x=; echo "" "$x" "a$x"', 0, "  a\n");
  compare("x='*'; echo \"$x\"; y='a b'; for i in \"$y\" b; do echo \"$i\"; done", 0, "*\na b\nb\n");
  compare("false && echo a || echo b; true || echo c; echo $?", 0, "b\n0\n");
  compare("foo && echo yes || echo no", 0, "keptno\n");
  compare("if false; then echo a; elif cat /none; then echo b; else echo c; fi; if false; then echo d; fi; echo $?", 0, "c\n0\n");
  compare("i=; for n in 1 2 3; do i=$i$n; done; echo \"$i\"; while false; do echo; done; echo $?", 0, "123\n0\n");
  compare("false; for n in a b; do false; done; echo $?; until true; do echo; done; echo \"$#\" \"$@\"", 0, "1\n0\n");
  compare("if true\nthen\n  for i in a \\\n b\n  do echo \"$i\"; done\nfi", 0, "a\nb\n");
  compare("x=1; x=$x$x; x=\"$x\"'-'$x; echo \"$x\" a\\ b \"q\\$x\\\"\" \\$x", 0, "11-11 a b q$x\" $x\n");
  compare("x=" + "y".repeat(4000) + "' z'; echo \"$x\"", 0, "y".repeat(4000) + " z\n");
  const loops = [{ name: "maxLoopIterations", value: 3n }];
  compare("while true; do echo; done", 126, "\n\n\n", undefined, loops);
  compare("for i in a b c d; do echo \"$i\"; done", 126, "", undefined, [{ name: "maxArrayElements", value: 2n }]);
  compare("x='\u00e9\u00e9\u00e9'; echo \"$x\"", 0, "\u00e9\u00e9\u00e9\n", undefined, [{ name: "maxStringLength", value: 4n }]);
  compare("for i in a b c d; do echo \"$i\"; done", 126, "a\nb\nc\n", undefined, loops);
  for (const [value, status, out] of [[3n, 126, "1\n2\n"], [4n, 0, "1\n2\n3\n"]]) {
    compare("for i in 1 2 3; do echo \"$i\"; done", status, out, undefined, [{ name: "maxCommandCount", value }]);
  }
});

if (candidate) test("SZ-BC2 S2a-1 and S2a-2 review rows and differential fuzz agree or return unsupported", () => {
  const exec = (mod, script, fuel = fuels.at(-1)) => {
    const { fiber, vfs } = spawn(mod, script);
    let calls = 0, step = fiber.run(fuel);
    for (let i = 0; i < 20000 && step.tag !== "done"; i++) {
      if (step.tag === "out-of-fuel") { step = fiber.run(fuel); continue; }
      calls++;
      step = fiber.resume(step.val.epoch, { tag: "command-exit", val: 0 });
    }
    assert.equal(step.tag, "done");
    const r = {
      exit: step.val.exitCode, status: step.val.status, calls, dirty: vfs.takeDirty().length,
      out: dec(fiber.takeStdout(65536)), err: dec(fiber.takeStderr(65536)),
    };
    fiber[Symbol.dispose]?.();
    vfs[Symbol.dispose]?.();
    return r;
  };
  const checkDiff = (script, fuel) => {
    const old = exec(shipped, script, fuel);
    const cur = exec(candidate, script, fuel);
    if (cur.err === "sh2: unsupported\n") {
      assert.equal(cur.exit, 2, script);
      assert.equal(cur.status, "completed", script);
      assert.equal(cur.out, "", script);
      assert.equal(cur.calls, 0, script);
      assert.equal(cur.dirty, 0, script);
      return { old, cur, unsup: true };
    }
    assert.deepEqual(cur, old, script);
    return { old, cur, unsup: false };
  };
  for (const script of [
    "f() { echo a; }; f", "foo() { echo a; }; foo",
    "cat <<EOF\n it's\nEOF", "echo a\ncat <<EOF\n'\nEOF",
    "{> { do", "]] && $x\n time time \tdo", "foo=(a b)", "echo $'a\\''",
    "for i; do echo $i; done", "for i\ndo echo $i; done", "a\"\"=1; echo $?", "a''=1; echo $?", "a\"b\"=1; echo $?",
    "a\\b=1; echo $?", "b=c; a${b}=1; echo $?", "x='/m/*'; echo $x", "x='*'; echo $x", "true && ; echo a",
    "until true; do echo; done until true; do echo; done", "echo $LINENO\necho $LINENO", "for i in 1 2; do\necho $LINENO\ndone",
    "echo hi; x=; for i in $x; do echo $i; done; echo \"[$_]\"", "echo \"$*\"",
  ]) {
    for (const fuel of [1n, 4096n, fuels.at(-1)]) {
      const { old, unsup } = checkDiff(script, fuel);
      assert.notEqual(old.exit, 2, script);
      assert.equal(unsup, true, script);
    }
  }
  for (const script of [
    "echo `x", "echo $(echo", "echo $((1", "echo <(x", "echo ${abc",
    "if true; then echo a", "for i in a; do echo $i", "for", "foo ( )",
    "<<<\"`` `", "echo a\u3000# it's\n echo b", "echo a )", "echo a ;; echo b",
    "|| echo a", "& echo a", "echo a; ; 'x", "echo a; ; echo b", "foo; if true; then fi", "foo; for x in a; do done",
    "foo; if true; then echo; else echo; else echo; fi", "foo; while true; do echo", "foo; for",
    "echo " + "${a:-".repeat(201),
    "echo " + "a ".repeat(100000), "echo a\n".repeat(33334), "echo a; ".repeat(10001),
    "for i in a; echo hi; do echo $i; done", "for i in a\necho hi\ndo echo $i; done", "if true; echo a; fi",
    "if ; then echo a; fi", "while ; do echo a; done", "if true; then ; fi", "while false; do ; done",
    "for ; do echo a; done", "for i in a;; do echo $i; done", "for i in a\n; do echo $i; done",
    "for i in a do echo $i; done", "for i foo a; do echo $i; done", "for i 'in' a; do echo $i; done", "IFS=: while\na\\ b",
    "for if in a b; do echo $if; done",
  ]) {
    for (const fuel of [1n, 4096n, fuels.at(-1)]) assert.equal(checkDiff(script, fuel).old.exit, 2, script);
  }
  for (const script of ["echo hi; x=1; echo \"[$_]\"", "echo a; if", "echo a; (", "x='\u00e9\u00e9'; echo \"$x\" $?",
    "for i in a b; do echo \"$i\" && false || echo $?; done; echo $#"]) {
    for (const fuel of [1n, 4096n, fuels.at(-1)]) assert.equal(checkDiff(script, fuel).unsup, false, script);
  }
  const toks = [
    "echo", "cat", "foo", "a", "'hi'", "''", "'", "-n", "a=1", ";", ";;", "\n",
    "|", "||", "&", "&&", "(", ")", "{", "}", "[[", "]]", "<", ">",
    "f() { echo a; }", "<<EOF\n it's\nEOF", "<<<\"`", "`x", "$(x", "$((1", "${a", "<(x", "\"x",
    "if", "then", "elif", "else", "fi", "for", "while", "until", "do", "done",
    "case", "in", "esac", "function", "time", "coproc", "!", "# cmt", "\u3000", "\\\n",
  ];
  let seed = 0x52a1c0de;
  const rng = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296);
  for (let i = 0; i < 600; i++) {
    let s = "";
    for (let j = 0, n = 1 + Math.floor(rng() * 7); j < n; j++) {
      if (j) s += rng() < 0.7 ? " " : (rng() < 0.5 ? "\n" : "");
      s += toks[Math.floor(rng() * toks.length)];
    }
    checkDiff(s, i < 60 ? 1n : fuels.at(-1));
  }
  const grammar = [
    "if", "then", "elif", "else", "fi", "while", "until", "for", "i", "in", "do", "done", ";", "\n", "&&", "||",
    "echo", "true", "false", "foo", "x=1", "x=$x$?", "\"$x\"", "$x", "$?", "\"$@\"", "\"$*\"", "a", "'b c'",
    "a\\b=1", "a\"\"=1", "$LINENO", "\"$_\"", "IFS=:",
  ];
  for (let i = 0; i < 800; i++) {
    let s = "";
    for (let j = 0, n = 2 + Math.floor(rng() * 10); j < n; j++) s += (j ? " " : "") + grammar[Math.floor(rng() * grammar.length)];
    checkDiff(s, [1n, 4096n, fuels.at(-1)][i % 3]);
  }
  // Valid nested scripts: most must run on the candidate and match the shipped engine.
  const pick = a => a[Math.floor(rng() * a.length)];
  const cmd = () => pick(["echo a", "true", "false", "foo", "x=$x$?", "echo \"$x\" $?", "echo \"$_\"", "cat /none", "x=1"]);
  const list = d => { let t = stmt(d); while (rng() < 0.4) t += pick([" && ", " || ", "; ", "\n"]) + stmt(d); return t; };
  const stmt = d => {
    const r = d > 0 ? rng() : 0;
    if (r < 0.55) return cmd();
    if (r < 0.75) return `if ${list(d - 1)}; then ${list(d - 1)};${rng() < 0.5 ? ` elif ${cmd()}; then ${list(d - 1)};` : ""}${rng() < 0.5 ? ` else ${list(d - 1)};` : ""} fi`;
    if (r < 0.9) return `for i in a "b c"; do ${list(d - 1)}; done`;
    return `${pick(["while false", "until true", "while cat /none"])}; do ${list(d - 1)}; done`;
  };
  let ran = 0;
  for (let i = 0; i < 300; i++) if (!checkDiff(list(3), [1n, 4096n, fuels.at(-1)][i % 3]).unsup) ran++;
  assert.ok(ran > 150, String(ran));
});

test("SZ-BC2 S2a-3 pipelines, isolated stages, builtins and mounted I/O match on both cores", () => {
  compare("echo hi | cat", 0, "hi\n");
  compare("printf 'a\\nb\\n' | cat | wc -l", 0, "2\n");
  compare('echo "" | cat', 0, "\n");
  compare("false | true; echo $?; set -o pipefail; false | true; echo $?", 0, "0\n1\n");
  compare("! false; echo $?; ! true | false; echo $?", 0, "0\n0\n");
  compare("x=1; x=2 | echo \"$x\"; echo \"$x\"", 0, "1\n1\n");
  compare("set -- a b; set -- c | echo $#; echo $# \"$1\" \"$2\"", 0, "2\n2 a b\n");
  compare("exit 3 | echo ok; echo $?; if true; then exit 4; echo no; fi | cat; echo $?", 0, "ok\n0\n0\n");
  compare("exit 5; echo never", 5, "");
  compare("v=1; while [ \"$v\" = 1 ]; do echo once; v=0; done; for w in; do echo never; done; echo after", 0, "once\nafter\n");
  compare("foo | cat", 0, "kept");
  compare("nosuchcmd", 127, "");
  const r = compare("echo aaaaaaaaaaaa | cat", 126, "", undefined, [{ name: "maxOutputSize", value: 8n }]);
  assert.equal(r.result.limitName, "maxOutputSize");
  const runLs = (mod, fuel) => {
    const { fiber, vfs } = spawn(mod, "ls /m");
    vfs.mountHost(enc("/m"), 7);
    const dir = { kind: "directory", size: 0n, mode: 0o755, mtimeMs: 0n, dev: 1n, ino: 1n };
    const file = { kind: "file", size: 1n, mode: 0o644, mtimeMs: 0n, dev: 1n, ino: 2n };
    let step = fiber.run(fuel), n = 0;
    for (; n < 200 && step.tag !== "done"; n++) {
      if (step.tag === "out-of-fuel") { step = fiber.run(fuel); continue; }
      const { epoch, req } = step.val;
      assert.equal(req.tag, "fs-batch");
      if (mod === candidate) assert.throws(() => fiber.resume(epoch, { tag: "fs", val: [{ tag: "ok", val: { tag: "flag", val: true } }] }), { code: "bad-state" });
      const replies = req.val.ops.map(({ tag }) => tag === "stat" || tag === "lstat"
        ? { tag: "ok", val: { tag: "info", val: dir } }
        : tag === "real-path" ? { tag: "ok", val: { tag: "path", val: enc("/m") } }
        : tag === "read-dir-plus"
          ? { tag: "ok", val: { tag: "entries-plus", val: [{ name: enc("b"), info: file }, { name: enc("a"), info: file }] } }
          : { tag: "ok", val: { tag: "entries", val: [{ name: enc("b"), kind: "file" }, { name: enc("a"), kind: "file" }] } });
      step = fiber.resume(epoch, { tag: "fs", val: replies });
    }
    assert.equal(step.tag, "done");
    return { exit: step.val.exitCode, out: dec(fiber.takeStdout(1024)), err: dec(fiber.takeStderr(1024)) };
  };
  const expLs = runLs(shipped, fuels.at(-1));
  assert.deepEqual(expLs, { exit: 0, out: "a\nb\n", err: "" });
  for (const fuel of fuels) {
    assert.deepEqual(runLs(shipped, fuel), expLs);
    if (candidate) assert.deepEqual(runLs(candidate, fuel), expLs);
  }
});

if (candidate) test("SZ-BC2 S2a-3 stage A hand, rejection and 2,000 generated sets agree on both cores", async () => {
  const { loadSet, inputOf } = await import("../proto/bc/tools/case.mjs");
  const { runCase, rejects } = await import("../proto/bc/tools/run.mjs");
  const { scripts } = await import("../proto/bc/tools/generate.mjs");
  const { instantiate } = await import("../dist/js/kernel/kernel.js");
  const withFuel = (module, fuel) => ({
    module,
    instantiate: (m, imports) => {
      const inst = instantiate(m, imports);
      const run = inst.engine.Fiber.prototype.run;
      inst.engine.Fiber.prototype.run = function (n) { return run.call(this, n === 0n ? n : fuel); };
      return inst;
    },
  });
  const baseK = withFuel(shipped, fuels.at(-1));
  const candKs = fuels.map(f => [f, withFuel(candidate, f)]);
  // Unquoted expansions other than $? and $# and the diagnostics the candidate does not
  // model end with unsupported before any effect, the same way at every fuel.
  const agree = async (inp, label) => {
    const old = await runCase(inp, { kernel: baseK });
    const seen = [];
    for (const [f, k] of candKs) {
      const cur = await runCase(inp, { kernel: k });
      const same = JSON.stringify(cur) === JSON.stringify(old);
      if (!same) assert.deepEqual({ ...cur, err: cur.err === "sh2: unsupported\n" }, { out: "", err: true, exit: 2, host: null, vfs: {} }, `${label} @${f}`);
      seen.push(same);
    }
    assert.ok(seen.every(x => x === seen[0]), label);
    return seen[0];
  };
  const handA = loadSet(new URL("../proto/bc/corpus/hand/a.jsonl", import.meta.url));
  assert.equal(handA.length, 40);
  const rejectedA = [];
  for (const c of handA) if (!await agree(inputOf(c), c.id)) rejectedA.push(c.id);
  assert.deepEqual(rejectedA, ["a/assign-echo", "a/assign-brace", "a/assign-chain", "a/for-words", "a/positional-first",
    "a/positional-zero", "a/err-unclosed-quote", "a/err-if-unclosed", "a/err-for-unclosed", "a/err-leading-semicolon"]);
  const unsupA = loadSet(new URL("../proto/bc/corpus/hand/unsupported.jsonl", import.meta.url)).filter(c => c.stage === "A");
  assert.equal(unsupA.length, 16);
  // Stage B constructs admitted by S2b must match the shipped engine.
  const admitted = new Set(["a/unsupported-until", "a/unsupported-echo-n", "a/unsupported-arith", "a/unsupported-dbracket"]);
  for (const c of unsupA) {
    const inp = inputOf(c);
    const old = admitted.has(c.id) ? await runCase(inp, { kernel: baseK }) : null;
    for (const [f, k] of candKs) {
      const cur = await runCase(inp, { kernel: k });
      if (old) assert.deepEqual(cur, old, `${c.id} @${f}`);
      else {
        assert.ok(rejects(cur), `${c.id} @${f}: ${JSON.stringify(cur)}`);
        assert.equal(cur.out, "", c.id);
        assert.equal(cur.hreq, undefined, c.id);
        assert.equal(cur.hread, undefined, c.id);
        assert.deepEqual(cur.host ?? {}, {}, c.id);
      }
    }
  }
  const { scripts: gen } = scripts("A", 2000);
  const counts = new Map();
  for (const { script } of gen) counts.set(script, (counts.get(script) ?? 0) + 1);
  let weighted = 0, matched = 0;
  for (const [script, n] of counts) {
    if (await agree({ script }, script)) matched += n;
    weighted += n;
  }
  assert.equal(weighted, 2000);
  assert.ok(matched >= 1335, `matched ${matched}`);
});

test("SZ-BC2 S2b stage B rows match on both cores", () => {
  compare("echo -n hi; echo -e 'a\\tb'; echo -E 'a\\tb'; echo -ne 'x\\ny'", 0, "hia\tb\na\\tb\nx\ny");
  compare("x=-n; echo \"$x\" a; echo -- -n; echo '-n' x; echo -nn y; echo -e '\\x41\\0101'; echo -e 'a\\c' b; echo", 0, "a-- -n\nx-nn y\nAA\na\n");
  compare("a=4; echo $((2+3)) $((7-2)) $((a+1)) \"$((a - 10))x\"; echo $((0+0)) $? $((08+1)); echo $?", 0, "5 5 5 -6x\n1\n");
  compare("a=b; b=3; x=$((a+1)); echo \"$x\"; a='1 2'; echo $((a+1)) && echo y || echo n; x=$((a-1)); echo \"[$x]\" $?", 0, "4\nn\n[4] 1\n");
  compare("x=$((9-1)); echo \"$x\" $((99999999999999999999+1)) $((u-u))", 0, "8 9007199254740992 0\n");
  compare("v=; w=1; x=${u:-d}; echo \"${v:-e}\" \"${w:-f}\" \"$x\" \"${u:-a b}\"; set -- p; echo \"${1:-z}${2:-z}\"", 0, "e 1 d a b\npz\n");
  compare("echo \"$((1+1))\" | cat; x=1 | echo \"${x:-unset}\"", 0, "2\nunset\n");
  compare("v=a; [[ a == a ]] && echo y; [[ \"$v\" = b ]] || echo n; [[ $u == \"\" ]]; echo $?; ! [[ a == a ]] | cat; echo $?", 0, "y\nn\n0\n1\n");
  compare("x=1; [[ \"$x\" == 1 ]]; echo \"$_\"; v='a b'; if [[ \"${u:-x}\" == \"$v\" ]]; then echo t; else echo f; fi", 0, "\nf\n");
  compare("v=$(false); echo $?; x=1; v=$(x=2; echo \"$x\"; exit 3); echo \"$x$v\" $?; echo \"[$(printf 'a\\n\\n')]$(echo b | cat)\" \"$()\"", 0, "1\n12 3\n[a]b \n");
  compare("echo \"$(exit 3)\" $?; v=$(set -- a b; echo $#); echo \"$v $#\"; [[ $(echo a) == a ]] && echo \"$(foo)x\"; echo \"$(nosuch)\" $?", 0, " 3\n2 0\nkeptx\n 127\n");
  compare("v=\"$(echo \"a$(echo \"b$(echo c; exit 4)\" $?)\")\"; echo \"$v\" $?; echo \"[$(echo \"$(false | echo in)\")]\"", 0, "abc 4 0\n[in]\n");
  compare("echo \"$(echo aaaaaaaaaaaa)\"", 126, "", undefined, [{ name: "maxOutputSize", value: 8n }]);
  compare("v=$(echo a; echo b); echo \"$v\"", 126, "", undefined, [{ name: "maxCommandCount", value: 2n }]);
  for (const [value, status, out] of [[1n, 126, ""], [2n, 0, "y\n"]]) {
    compare("[[ a == a ]] && echo y", status, out, undefined, [{ name: "maxCommandCount", value }]);
  }
  for (const script of ["[[ a == ]]", "[[ a == a* ]]", "[[ -z $v ]]", "[[ a == $p ]]", "[[ a == a ]] x", "[[ a ==\n a ]]", "[[ $((1+1)) == 2 ]]",
    "echo $(echo hi)", "echo \"$(echo $(echo x))\"", "echo \"$(echo #)\"", "echo \"$(echo hi\"", "echo \"$((echo a) )\"", "echo $((2*3))", "echo $((2+))", "echo ${u:-x}", "echo \"${u:-$v}\"", "echo \"${u:=x}\"", "for i in $((1+1)); do :; done", "echo $((LINENO+1))", "echo \"$(echo \"$(echo \"$(echo \"$(echo x)\")\")\")\"", "echo $((a++))", "echo \"${@:-x}\""]) {
    if (!candidate) break;
    const r = run(candidate, "foo; " + script, 1n);
    assert.deepEqual([r.result.exitCode, dec(r.err), r.calls.length], [2, "sh2: unsupported\n", 0], script);
  }
});
