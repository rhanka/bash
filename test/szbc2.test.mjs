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

function spawn(module, script, overrides = [], grants = { customCommands: true, hostFs: true }) {
  let engine;
  const hooks = internal({ onEngine: e => { engine = e; } });
  hooks.kernel.module = module;
  new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1000000n);
  const shell = engine.Shell.create(vfs, {
    limits: { profile: "contain", overrides }, grants,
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
  const r = run(candidate, "foo; case x in x) break;; esac", 1n);
  assert.equal(r.calls.length, 0);
  assert.equal(r.result.exitCode, 2);
  assert.equal(dec(r.err), "sh2: unsupported\n");
  for (const script of ["foo; echo ~", "foo; echo " + "x".repeat(4096) + "; echo ~",
    "foo; x=1 echo", "foo; echo x$@", "foo; for ((a;b)); do echo; done", "foo; echo a &&", "foo; if true; then echo; fi > o | cat"]) {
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
  compare("x='a  b'; echo $x \"$x\" ${x}c \"${x}\"", 0, "a b a  b a bc a  b\n");
  compare('x=; echo "" $x "$x" a$x', 0, "  a\n");
  compare("IFS=:; x=a::b; for i in $x; do echo \"[$i]\"; done; echo $?", 0, "[a]\n[]\n[b]\n0\n");
  compare("x='*'; echo \"$x\"; y='a b'; for i in \"$y\" $y; do echo $i; done", 0, "*\na b\na\nb\n");
  compare("false && echo a || echo b; true || echo c; echo $?", 0, "b\n0\n");
  compare("foo && echo yes || echo no", 0, "keptno\n");
  compare("if false; then echo a; elif cat /none; then echo b; else echo c; fi; if false; then echo d; fi; echo $?", 0, "c\n0\n");
  compare("i=; for n in 1 2 3; do i=$i$n; done; echo $i; while false; do echo; done; echo $?", 0, "123\n0\n");
  compare("false; for n in a b; do false; done; echo $?; until true; do echo; done; echo \"$#\" \"$@\"", 0, "1\n0\n");
  compare("if true\nthen\n  for i in a \\\n b\n  do echo $i; done\nfi", 0, "a\nb\n");
  compare("x=1; x=$x$x; x=\"$x\"'-'$x; echo $x a\\ b \"q\\$x\\\"\" \\$x", 0, "11-11 a b q$x\" $x\n");
  compare("x=" + "y".repeat(4000) + "' z'; echo $x", 0, "y".repeat(4000) + " z\n");
  const loops = [{ name: "maxLoopIterations", value: 3n }];
  compare("while true; do echo; done", 126, "\n\n\n", undefined, loops);
  compare("for i in a b c d; do echo \"$i\"; done", 126, "", undefined, [{ name: "maxArrayElements", value: 2n }]);
  compare("x='\u00e9\u00e9\u00e9'; echo \"$x\"", 0, "\u00e9\u00e9\u00e9\n", undefined, [{ name: "maxStringLength", value: 4n }]);
  compare("for i in a b c d; do echo $i; done", 126, "a\nb\nc\n", undefined, loops);
  for (const [value, status, out] of [[3n, 126, "1\n2\n"], [4n, 0, "1\n2\n3\n"]]) {
    compare("for i in 1 2 3; do echo $i; done", status, out, undefined, [{ name: "maxCommandCount", value }]);
  }
  for (const s of ["if true; then fi", "for x in a; do done", "if true; then echo; else echo; else echo; fi", "while true; do echo", "for"]) {
    assert.equal(compare("foo; " + s, 2, "").calls.length, 0);
  }
});

if (candidate) test("SZ-BC2 review rows and differential fuzz agree or return unsupported", () => {
  const exec = (mod, script, fuel = fuels.at(-1), ifs) => {
    const { fiber, vfs } = spawn(mod, script);
    const calls = [];
    let step = fiber.run(fuel);
    for (let i = 0; i < 20000 && step.tag !== "done"; i++) {
      if (step.tag === "out-of-fuel") { step = fiber.run(fuel); continue; }
      calls.push(step.val.req.tag === "custom-command" ? step.val.req.val.args.map(dec) : step.val.req.tag);
      if (ifs) fiber.assignVariable(step.val.epoch, enc("IFS"), enc(ifs), undefined);
      step = fiber.resume(step.val.epoch, { tag: "command-exit", val: 0 });
    }
    assert.equal(step.tag, "done");
    const r = {
      exit: step.val.exitCode, status: step.val.status, calls, dirty: vfs.takeDirty().length,
      env: step.val.env.map(v => `${dec(v.name)}=${dec(v.value)}`),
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
      assert.equal(cur.calls.length, 0, script);
      assert.equal(cur.dirty, 0, script);
      return { old, cur, unsup: true };
    }
    assert.deepEqual(cur, old, script);
    return { old, cur, unsup: false };
  };
  // S4c admits unterminated here-docs at EOF: they match the shipped engine.
  for (const script of ["cat <<EOF\n it's", "echo a\ncat <<EOF\n'"]) {
    for (const fuel of fuels) assert.equal(checkDiff(script, fuel).unsup, false, script);
  }
  for (const script of [
    "f() ( echo a ); f", "foo() { local a; }; foo",
    "{> { do", "]] && $x\n time time \tdo",
    "while true; do break | cat; done", "for ((a;b)); do echo; done",
    "b=c; a${b}=1; echo $?", "true && ; echo a",
    "until true; do echo; done until true; do echo; done", "echo $LINENO\necho $LINENO", "for i in 1 2; do\necho $LINENO\ndone",
    "timeout 1 echo a", "echo a | timeout 1 cat", "timeout 1 foo", "env echo a", "env A=1 echo a", "env -i echo a", "env a b",
    "echo a | xargs echo", "echo \"a b\" | xargs -n 1", "bash -c \"echo a\"", "sh -c \"echo a\"", "echo \"echo a\" | sh",
    "sh -c \"exit 3\"; echo $?", "bash a b", "'time' echo a",
    "set -e; false; echo no", "set -o errexit; true | false; echo no", "set -o pipefail -e; false | true; echo no",
    "set -u; if true; then echo $nope; fi", "set -x; echo hi | cat", "set -v; echo a", "set -n; echo a", "'set' -e",
    "false | true; echo \"[$PIPESTATUS]\"; echo \"[$PIPESTATUS]\"", "false | true; true; echo \"[$PIPESTATUS]\"",
    "true|true; echo; echo $PIPESTATUS", "false | true; printf '%s\\n' $PIPESTATUS",
    "echo | ;", "echo | ; echo b", "true|;", "x=1||;", "cat|;", "echo a |\n;", "if true; then echo | ; fi",
    "if echo | ; then echo; fi", "! !;", "! !",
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
  for (const script of [
    "echo hi; x=1; echo \"[$_]\"", "echo a; if", "echo a; (", "x='\u00e9\u00e9'; echo \"$x\" $?",
    "for i in a b; do echo \"$i\" && false || echo $?; done; echo $#",
    "echo \"$*\" x", "for i in \"$*\"; do echo \"[$i]\"; done", "foo \"$*\"", "printf '[%s]' \"$*\"; echo",
    "echo a; set", "x=1; set", "true; set | cat", "false | true; true; set", "false | true; set",
    "echo 'a\nb' x", "echo \"a\nb\" x", "echo \"\\\n\" \"a\\\nb\"", "echo \"a\nb\" # cmt",
    "for i in 'a\nb' c; do echo \"[$i]\"; done", "for i in \"a\nb\" c; do echo \"[$i]\"; done",
    "echo | for i in \"\"; do y=2; echo $_; done", "IFS=:; echo $?", "echo a\\\nb",
    `for IFS in '${":".repeat(4096)}'; do echo $? $#; done`, `for IFS in '${":".repeat(8192)}'; do echo $?; done`,
    "true &&\n y=1", "x=1 &&\n y=2", "false ||\n y=1", "true ||\n y=1", "false &&\n y=1",
    "true &&\n set -o pipefail", "echo a &&\n set -- a b", "true | cat &&\n y=1",
    "true || true &&\n y=1", "! true ||\n y=1", "true &&\n\n y=1",
  ]) {
    for (const fuel of [1n, 4096n, fuels.at(-1)]) {
      const r = checkDiff(script, fuel);
      assert.equal(r.unsup, false, script);
      if (script === "true &&\n y=1") assert.deepEqual(r.cur.env, ["y=1", "?=0"]);
    }
  }
  // A custom command leaves a long IFS: the next split words still agree.
  const host = "foo; echo $? $#; for i in a; do echo $?; done", ifs = ":".repeat(4096);
  for (const fuel of [1n, 4096n, fuels.at(-1)]) assert.deepEqual(exec(candidate, host, fuel, ifs), exec(shipped, host, fuel, ifs));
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
    if (s === "-n\n} echo \\\n do") {
      // S4c rejects root `}` at compile time before running `-n`; shipped runs `-n` first (exit 2).
      for (const fuel of fuels) {
        const old = exec(shipped, s, fuel), cur = exec(candidate, s, fuel);
        assert.deepEqual([old.exit, cur.exit, cur.out, cur.calls.length, cur.dirty], [2, 2, "", 0, 0], s);
        assert.equal(cur.err, "bash: syntax error: Parse error at 1:1: syntax error near unexpected token `}'\n", s);
      }
      continue;
    }
    checkDiff(s, i < 60 ? 1n : fuels.at(-1));
  }
  const grammar = [
    "if", "then", "elif", "else", "fi", "while", "until", "for", "i", "in", "do", "done", ";", "\n", "|", "!", "&&", "||",
    "echo", "true", "false", "foo", "set", "set -e", "set -o pipefail", "env", "sh", "timeout", "xargs",
    "x=1", "x=$x$?", "\"$x\"", "$x", "$?", "\"$@\"", "\"$*\"", "a", "'b c'", "'a\n  b'", "\"a\n\tb\"", "\"\\\n\"", "# c",
    "a\\b=1", "a\"\"=1", "$LINENO", "$PIPESTATUS", "\"$_\"", "IFS=:", "$x\\\ny", "\"$x\\\ny\"", "$x\\\n b", "&&\n", "||\n",
  ];
  for (let i = 0; i < 1000; i++) {
    let s = "";
    for (let j = 0, n = 2 + Math.floor(rng() * 10); j < n; j++) s += (j ? " " : "") + grammar[Math.floor(rng() * grammar.length)];
    checkDiff(s, [1n, 4096n, fuels.at(-1)][i % 3]);
  }
  // Valid nested scripts with pipelines, negation, set and "$*": most must run and match shipped.
  const pick = a => a[Math.floor(rng() * a.length)];
  const cmd = () => pick(["echo a", "true", "false", "foo", "x=$x$?", "echo \"$x\" $?", "echo \"$_\"", "echo \"$*\" x", "cat /none", "x=1", "set -- a b", "echo 'a\n b' c", "echo \"$x\n\" $?"]);
  const pipe = d => { let t = (rng() < 0.2 ? "! " : "") + stmt(d); if (rng() < 0.35) t += " | " + pick(["cat", "wc -l", "echo ok"]); return t; };
  const list = d => { let t = pipe(d); while (rng() < 0.4) t += pick([" && ", " || ", " &&\n ", " ||\n ", "; ", "\n"]) + pipe(d); return t; };
  const stmt = d => {
    const r = d > 0 ? rng() : 0;
    if (r < 0.55) return cmd();
    if (r < 0.75) return `if ${list(d - 1)}; then ${list(d - 1)};${rng() < 0.5 ? ` elif ${cmd()}; then ${list(d - 1)};` : ""}${rng() < 0.5 ? ` else ${list(d - 1)};` : ""} fi`;
    if (r < 0.9) return `for ${pick(["i", "IFS"])} in a "b c" 'd\n e' "$*"; do ${list(d - 1)}; done`;
    return `${pick(["while false", "until true", "while cat /none"])}; do ${list(d - 1)}; done`;
  };
  let ran = 0;
  for (let i = 0; i < 400; i++) if (!checkDiff(list(3), [1n, 4096n, fuels.at(-1)][i % 3]).unsup) ran++;
  assert.ok(ran > 200, String(ran));
  // Review 330: aborts skip inline bodies, capture statuses stay with their command, `[[ ! ...` is rejected.
  // A one-shot shared call past one slice (long arithmetic, 2,000 arguments) completes.
  const long = "1" + "+1".repeat(2000);
  for (const [script, ok] of [
    ["echo $((08+1)) \"$(echo one; echo two)\"", 1], ["echo $((08+1)) \"$(echo one; foo)\"", 1],
    ["a=$((08+1)) b=\"$(echo one)\"; echo \"$a:$b\" $?", 1], ["for i in x y; do echo $((08+1)) \"$(echo a)\"; echo \"$i\"; done", 1],
    ["echo \"$((08+1))$(echo boom)\"; echo $?", 1], ["[[ \"$(exit 3)\" == x ]]; a=1; echo $?", 1],
    ["if [[ \"$(exit 3)\" == x ]]; then echo y; else a=1; fi; echo $?", 1], ["for i in \"$(exit 3)\"; do a=1; done; echo $?", 1],
    ["echo \"$(exit 3)\" $((08+1)); a=1; echo $?", 1], ["a=$(exit 3) b=$((08+1)); c=1; echo $?", 1],
    ["[[ x = a\\* ]] || [[ $(echo a) = \"\" ]] | x=\"a b\"; echo $?", 1],
    ["if for i in \"$(echo p)\"; do [[ a=b = $# ]]; done; then echo A; else if v=a; then echo THEN; else echo ELSE; fi; fi", 1],
    ["[[ \"!\" == ! ]]; echo $?; [[ a == ! ]]; echo $?; [[ \\! == '!' ]]; echo $?", 1],
    ["a='1+1+1+1+1+1'; echo $((a+1))", 1], [`a='${long}'; echo $((a+1))`, 1], [`a=b; b='${long}'; echo $((a+1))`, 1],
    ["set --" + " x".repeat(20) + "; echo $#", 1], ["set --" + " x".repeat(2000) + "; echo $#", 1], ["false | true; [[ a == a ]]; set; v=$(false | true); set", 1],
    ["[[ ! == a ]]; echo $?", 0], ["[[ ! == ! ]]; echo $?", 0], ["[[ -n == a ]]; echo $?", 0], ["set -- p; echo \"[${#:-fallback}]\"", 1],
  ]) {
    for (const fuel of [1n, 4096n, fuels.at(-1)]) assert.equal(checkDiff(script, fuel).unsup, !ok, script);
  }
  // Stage B fuzz: aborts, substitutions, conditions and defaults around bare assignments.
  const bpart = () => pick(["$((08+1))", "$((a+1))", "\"$(exit 3)\"", "\"$(echo a; echo b)\"", "\"$(foo)\"", "\"${u:-d}\"", "a", "$?"]);
  const bcmd = () => pick([
    () => "echo " + bpart() + " " + bpart(), () => "v=" + pick(["$(exit 2)", "$((08+1))", "$((a-1))", "\"$(echo x)\"", "1"]),
    () => "a=" + pick(["1", "b", "x"]) + " v=" + bpart(), () => `[[ ${bpart()} == ${pick(["a", "x", "\"\""])} ]]`, () => "echo -n " + bpart(),
  ])();
  const bstmt = d => {
    const r = d > 0 ? rng() : 0;
    if (r < 0.6) return bcmd() + (rng() < 0.2 ? " | cat" : "");
    if (r < 0.8) return `if ${bstmt(d - 1)}; then ${bstmt(d - 1)}; else ${bstmt(d - 1)}; fi`;
    return `for i in ${bpart()} b; do ${bstmt(d - 1)}; done`;
  };
  let bran = 0;
  for (let i = 0; i < 600; i++) {
    let t = bstmt(2);
    while (rng() < 0.5) t += pick(["; ", " && ", " || ", "\n"]) + bstmt(2);
    if (!checkDiff(t + "; echo $?", [1n, 4096n, fuels.at(-1)][i % 3]).unsup) bran++;
  }
  assert.ok(bran > 300, String(bran));
});

test("SZ-BC2 S2a-3 pipelines, isolated stages, builtins and mounted I/O match on both cores", () => {
  compare("echo hi | cat", 0, "hi\n");
  compare("printf 'a\\nb\\n' | cat | wc -l", 0, "2\n");
  compare('echo "" | cat', 0, "\n");
  compare("false | true; echo $?; set -o pipefail; false | true; echo $?", 0, "0\n1\n");
  compare("! false; echo $?; ! true | false; echo $?", 0, "0\n0\n");
  compare("x=1; x=2 | echo $x; echo $x", 0, "1\n1\n");
  compare("set -- a b; set -- c | echo $#; echo $# $1 $2", 0, "2\n2 a b\n");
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
  const runHost = (mod, script, fuel) => {
    const grants = { customCommands: true, hostFs: true, realClock: true, realSleep: true, network: true };
    const { fiber, vfs } = spawn(mod, script, [], grants);
    vfs.mountHost(enc("/m"), 7);
    const dir = { kind: "directory", size: 0n, mode: 0o755, mtimeMs: 0n, dev: 1n, ino: 1n };
    const file = { kind: "file", size: 1n, mode: 0o644, mtimeMs: 0n, dev: 1n, ino: 2n };
    let step = fiber.run(fuel);
    for (let n = 0; n < 400 && step.tag !== "done"; n++) {
      if (step.tag === "out-of-fuel") { step = fiber.run(fuel); continue; }
      const { epoch, req } = step.val;
      let reply;
      if (req.tag === "clock" || req.tag === "trace-clock") reply = { tag: "clock", val: { wallMs: 1700000000000n, monotonicNs: 1n } };
      else if (req.tag === "sleep") reply = { tag: "completed" };
      else if (req.tag === "fetch") reply = { tag: "fetched", val: { status: 200, statusText: "OK", url: "http://example.com", headers: [], redirectChain: [] } };
      else reply = { tag: "fs", val: req.val.ops.map(({ tag }) => tag === "stat" || tag === "lstat"
        ? { tag: "ok", val: { tag: "info", val: dir } }
        : tag === "walk" ? { tag: "ok", val: { tag: "entries-plus", val: [{ path: enc("/m/d/f"), info: file }] } }
        : tag === "read-dir" ? { tag: "ok", val: { tag: "entries", val: [{ name: enc("f1"), kind: "file" }] } }
        : { tag: "ok", val: { tag: "none" } }) };
      if (req.tag === "fetch") fiber.pushCallData(epoch, "body", enc("ok"));
      step = fiber.resume(epoch, reply);
    }
    assert.equal(step.tag, "done");
    return { exit: step.val.exitCode, out: dec(fiber.takeStdout(4096)), err: dec(fiber.takeStderr(4096)) };
  };
  for (const script of ["chmod -R 755 /m/d", "x='/m/*'; echo $x", "date +%s | cat", "sleep 1", "curl -s http://example.com"]) {
    const exp = runHost(shipped, script, fuels.at(-1));
    assert.equal(exp.exit, 0, script);
    for (const fuel of [1n, 4096n, fuels.at(-1)]) {
      assert.deepEqual(runHost(shipped, script, fuel), exp, script);
      if (candidate) assert.deepEqual(runHost(candidate, script, fuel), exp, script);
    }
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
  const handA = loadSet(new URL("../proto/bc/corpus/hand/a.jsonl", import.meta.url));
  assert.equal(handA.length, 40);
  for (const c of handA) {
    const inp = inputOf(c);
    const old = await runCase(inp, { kernel: baseK });
    for (const [f, k] of candKs) assert.deepEqual(await runCase(inp, { kernel: k }), old, `${c.id} @${f}`);
  }
  const unsupA = loadSet(new URL("../proto/bc/corpus/hand/unsupported.jsonl", import.meta.url)).filter(c => c.stage === "A");
  assert.equal(unsupA.length, 16);
  // Stage B, S5c and S6a constructs admitted by the candidate must match the shipped engine.
  const admitted = new Set(["a/unsupported-until", "a/unsupported-echo-n", "a/unsupported-arith", "a/unsupported-dbracket",
    "a/unsupported-heredoc", "a/unsupported-group", "a/unsupported-subshell", "a/unsupported-case", "a/unsupported-param-default",
    "a/unsupported-function", "a/unsupported-cmdsub",
    // S2c-2 / S6a: literal host-mount and descriptor redirections.
    "a/unsupported-redirect-out", "a/unsupported-append", "a/unsupported-redirect-in", "a/unsupported-fd"]);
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
  let weighted = 0;
  for (const [script, n] of counts) {
    const old = await runCase({ script }, { kernel: baseK });
    for (const [f, k] of candKs) assert.deepEqual(await runCase({ script }, { kernel: k }), old, `${script} @${f}`);
    weighted += n;
  }
  assert.equal(weighted, 2000);
});

test("SZ-BC2 S2b stage B rows match on both cores", () => {
  // The recorded just-bash snapshots replay on both cores at every fuel.
  for (const name of ["stageb", "review330"]) {
    const [c, snap] = ["case", "snap"].map(k => JSON.parse(readFileSync(new URL(`./cases/szbc2/${name}.${k}.json`, import.meta.url))));
    c.steps.forEach((step, k) => compare(step.script, snap.steps[k].exitCode, snap.steps[k].stdout));
  }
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
  // S4c admits the comment-in-paren EOF diagnostic: it matches the shipped engine.
  compare("foo; echo \"$(echo #)\"", 2, "");
  for (const script of ["[[ a == ]]", "[[ a == a ]] x", "[[ a ==\n a ]]", "[[ $((1+1)) == 2 ]]",
    "echo \"$((echo a) )\"", "echo ${u:-$(echo x)}", "for i in $((1+1)); do :; done", "echo $((LINENO+1))", "echo \"$(echo \"$(echo \"$(echo \"$(echo x)\")\")\")\""]) {
    if (!candidate) break;
    const r = run(candidate, "foo; " + script, 1n);
    assert.deepEqual([r.result.exitCode, dec(r.err), r.calls.length], [2, "sh2: unsupported\n", 0], script);
  }
});

test("SZ-BC2 S2c-1 VFS redirections, FD cleanup, pipeline errors and rejections match on both cores", () => {
  const execVfs = (mod, script, fuel, cancelAt = 0, overrides = []) => {
    const { fiber, vfs } = spawn(mod, script, overrides);
    vfs.op({ tag: "mkdir", val: { path: enc("/d"), recursive: true } });
    for (const [p, b] of [["/in", "hello\nworld\n"], ["/big", "z".repeat(4096) + "\n"]])
      vfs.op({ tag: "write-file", val: { path: enc(p), data: enc(b), offset: undefined, truncate: true, mode: undefined, mtimeMs: undefined } });
    vfs.mountHost(enc("/m"), 7); vfs.takeDirty();
    const calls = []; let step = fiber.run(fuel);
    for (let i = 0; i < 30000 && step.tag !== "done"; i++) {
      if (step.tag === "out-of-fuel") { step = fiber.run(fuel); continue; }
      const { epoch, req } = step.val;
      calls.push(req.tag === "custom-command" ? Number(req.val.inputLen) : req.tag);
      if (req.tag === "custom-command") fiber.pushCallData(epoch, "stdout", enc("FOO\n"));
      if (cancelAt && calls.length === cancelAt) { step = { tag: "done", val: fiber.cancel("aborted") }; break; }
      step = fiber.resume(epoch, req.tag === "fs-batch" ? { tag: "fs", val: req.val.ops.map(() => ({ tag: "err", val: { code: "not-found", path: enc("/m/x") } })) } : { tag: "command-exit", val: 0 });
    }
    assert.equal(step.tag, "done", script);
    const dirty = vfs.takeDirty().map(p => dec(p.path)).sort();
    const files = Object.fromEntries(dirty.map(p => { try { const r = vfs.op({ tag: "read-file", val: { path: enc(p), offset: 0n, len: 65536 } }); return [p, r.tag === "ok" && r.val.tag === "data" ? dec(r.val.val) : r.tag]; } catch (e) { return [p, "err:" + e.code]; } }));
    const res = { exit: step.val.exitCode, status: step.val.status, limit: step.val.limitName, out: dec(fiber.takeStdout(65536)), err: dec(fiber.takeStderr(65536)), calls, dirty, files, env: step.val.env.map(v => `${dec(v.name)}=${dec(v.value)}`), cov: [...fiber.takeCoverage(4096)] };
    fiber[Symbol.dispose]?.(); vfs[Symbol.dispose]?.(); return res;
  };
  for (const [script, cancelAt, ov] of [
    ["echo hi > /a; echo bye >> /a; cat < /a; > /a echo ok; echo x > /a y >> /b z; cat /a; cat /b", 0, []],
    ["echo old > /f; echo hi > /f \"$(cat /f)\"; cat /f; nosuch 2> /e; echo $?; cat /e; cat 2> /e < /no; echo $?; cat /e", 0, []],
    ["x=$(exit 2) > /a; echo $?; x=$(exit 2) < /in; echo $?; echo hi; > /a; echo \"[$_]\"", 0, []],
    ["cat < /no | echo ok; echo $?; set -o pipefail; cat < /no | echo ok; echo $?; exit 3 > /a | cat; echo $?", 0, []],
    ["echo hi 1< /in; echo $?; echo hi 0> /a; cat /a; echo hi 3> /a; echo $?; echo hi > /d; echo $?; cat < /d; echo $?", 0, []],
    ["echo hi > /a; (", 0, []], ["echo $((08+1)) > /never; echo $?", 0, []], ["echo hi >", 0, []], ["echo hi > ;", 0, []], ["echo hi >\n", 0, []],
    ["foo < /in > /o; cat /o", 0, []], ["foo < /in > /o; foo > /o2", 1, []], ["cat < /big > /o; wc -c < /o", 0, []],
    ["echo hi > " + "x".repeat(1025), 0, []], ["cat < /in", 0, [{ name: "maxInputBytes", value: 4n }]],
    ["echo hi 3> /a", 0, [{ name: "maxFileDescriptors", value: 0n }]], ["printf aaaa > /a; echo aaaaaaaaaa", 0, [{ name: "maxOutputSize", value: 8n }]],
    ["echo hi > '$f'; cat '$f'; echo ok > \"\\$g\"; cat \"\\$g\"", 0, []],
    // Review-331 B1: hard-limit ordering before redirections (and N3 coverage parity).
    ["echo hi > /f", 0, [{ name: "maxArrayElements", value: 0n }]],
    ["echo a b c > /f; cat /f", 0, [{ name: "maxArrayElements", value: 1n }]],
    ["echo a b c > /f; cat /f", 0, [{ name: "maxArrayElements", value: 2n }]],
    ["echo a > /f b c", 0, [{ name: "maxArrayElements", value: 1n }]],
    ["echo a > /f b c", 0, [{ name: "maxArrayElements", value: 2n }]],
    ["echo a b > /f; cat /f", 0, [{ name: "maxArrayElements", value: 2n }]],
    ["cat < /in > /f; cat /f", 0, [{ name: "maxArrayElements", value: 0n }]],
    ["cat < /in", 0, [{ name: "maxArrayElements", value: 0n }]],
    ["nosuch > /f", 0, [{ name: "maxArrayElements", value: 0n }]],
    ["> /f", 0, [{ name: "maxArrayElements", value: 0n }]],
    ["[ -f /a ] 1> \"\"", 0, [{ name: "maxArrayElements", value: 2n }]],
    ["[ -f /a ] 1> .", 0, [{ name: "maxArrayElements", value: 2n }]],
    ["exit 3 2>> /a 1> .\n[ -f /a ] 2< . || wc -c 2>/b 2< /in; echo done", 0, [{ name: "maxArrayElements", value: 2n }]],
    ["echo a b c", 0, [{ name: "maxArrayElements", value: 1n }]],
  ]) {
    const exp = execVfs(shipped, script, fuels.at(-1), cancelAt, ov);
    for (const fuel of fuels) { assert.deepEqual(execVfs(shipped, script, fuel, cancelAt, ov), exp, script); if (candidate) assert.deepEqual(execVfs(candidate, script, fuel, cancelAt, ov), exp, `${script} @${fuel}`); }
  }
  if (!candidate) return;
  for (const [s, ov] of [
    // S2c-2 admits literal device, host-mount and descriptor targets; S6a adds 0<&3.
    ["echo a; f=/m/x; echo hi > \"$f\"", []], ["echo a; f=/dev/null; echo hi > \"$f\"", []], ["echo a > /zz; f=/dev/null; echo hi > \"$f\"", []],
    ["f=/dev/null; echo hi > /a > \"$f\"", []], ["echo a; echo hi > \"$(echo /a)\"", []],
    ["echo a; echo hi > \"${u:-/m/x}\"", []], ["echo a; echo hi > \"$(echo /dev/null)\"", []],
    ["[ -f /a ] 1> \"$x\"", []], ["[ -f /a ] 1> \"$x\"", [{ name: "maxArrayElements", value: 2n }]],
    ["foo; echo hi >&$f", []],
    ["foo; cat <<EOF; echo\nhi\nEOF", []], ["foo; echo hi {fd}>/a", []], ["foo; echo hi 16>/a", []], ["foo; echo hi > $f", []],
    ["foo; echo hi > /a*", []], ["foo; echo hi > /a; echo ~", []],
    ["foo; if true; then echo a; fi > /a | cat", []], ["foo; f() { echo a; } > /a; f", []], ["foo; f() { echo a > /a; exit; }; f", []],
  ])
    for (const fuel of fuels) assert.deepEqual([execVfs(candidate, s, fuel, 0, ov)].map(c => [c.exit, c.err, c.out, c.calls.length, c.dirty.length])[0], [2, "sh2: unsupported\n", "", 0, 0], `${s} @${fuel}`);
  let seed = 0x52c1a5a5, ran = 0;
  const rng = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296), pick = a => a[Math.floor(rng() * a.length)];
  const red = () => pick([">", ">>", "<", "1>", "2>", "2>>", "0<", "3>", "0>", "1<"]) + " " + pick(["/a", "/b", "/e", "/in", "/no", "/d", "'/a'", "\"/b\"", "\"$(echo /a)\"", "\"${u:-/b}\"", "/m/x", "/dev/null"]);
  for (let i = 0; i < 120; i++) {
    const s = pick(["echo a", "cat", "foo", "nosuch", "x=$(exit 2)", "echo $((08+1))", ""]) + " " + red() + (rng() < 0.5 ? " " + red() : "") + (rng() < 0.35 ? " | cat" : "") + "; echo $?";
    const fuel = fuels[i % 4], cur = execVfs(candidate, s, fuel);
    if (cur.err === "sh2: unsupported\n") assert.deepEqual([cur.exit, cur.out, cur.calls.length, cur.dirty.length], [2, "", 0, 0], s);
    else { assert.deepEqual(cur, execVfs(shipped, s, fuels.at(-1)), `${s} @${fuel}`); ran++; }
  }
  assert.ok(ran > 60, String(ran));
});

test("SZ-BC2 S3a arithmetic and condition rows match on both cores", () => {
  const [c, snap] = ["case", "snap"].map(k => JSON.parse(readFileSync(new URL(`./cases/szbc2/staged.${k}.json`, import.meta.url))));
  c.steps.forEach((step, k) => compare(step.script, snap.steps[k].exitCode, snap.steps[k].stdout));
  compare("echo $(( 1 + 2 * 3 )) $(( (1+2)*3 )) $(( 2**3**2 )) $(( -7%3 )) $(( 16#ff )) $(( 1 ? 2 : 3 ))", 0, "7 9 512 -1 255 2\n");
  compare("x=0; (( x++ || x++ )); echo $x $?; echo $(( 0 && y++ )) $(( 1 || (y=5) )) \"${y:-u}\"", 0, "2 0\n0 1 u\n");
  compare("echo $((1/0)) x; echo $?; ((1/0)); echo $?; (( 1 + )); echo $?; echo $(( 2+ )) z; (( 0 )); echo $?", 0, "1\n1\n1\n1\n");
  compare("echo $(( 9223372036854775807 + 1 )) $(( 2**64 )); x=5; echo $(( x /= 0 )); echo $x $?", 0, "9007199254740992 18446744073709552000\n5 1\n");
  compare("i=0; while (( i < 3 )); do echo $i; (( i++ )); done; ! (( i - 3 )) && echo three | cat", 0, "0\n1\n2\nthree\n");
  compare("[[ a < b && 3 -lt 10 ]]; echo $?; [[ b < a || 2 -ge 3 ]]; echo $?; [[ 1+1 -eq 2 ]]; echo $?; [[ x -eq 0 ]]; echo $?", 0, "0\n1\n0\n0\n");
  compare("p='a?c'; [[ abc == $p ]]; echo $?; [[ abc == \"$p\" ]]; echo $?; [[ 'a*' == \"a*\" ]]; echo $?; [[ a.c != a* ]]; echo $?", 0, "0\n1\n0\n1\n");
  compare("[[ ( a == b || c == c ) && ! ( d == e ) ]]; echo $?; [[ ! a ]]; echo $?; [[ -z \"\" && -n x ]]; echo $?; [[ $u ]]; echo $?", 0, "0\n1\n0\n1\n");
  compare("[[ abc =~ ^a.c$ ]]; echo $?; [[ abc =~ \"a.c\" ]]; echo $?; [[ a.c =~ 'a.c' ]]; echo $?; [[ a =~ [ ]]; echo $?", 0, "0\n1\n0\n1\n");
  compare("v=\"$( [[ ( a == a ) ]] && echo in )\"; echo \"$v\"; [[ a == a ]] | cat; echo $?", 0, "in\n0\n");
  for (const [value, status, out] of [[1n, 126, ""], [2n, 0, "y\n"]]) {
    compare("(( 1 )) && echo y", status, out, undefined, [{ name: "maxCommandCount", value }]);
  }
  // S4c admits literal-brace words inside [[ ]]: they match the shipped engine.
  compare("foo; [[ a{b == a ]]", 1, "kept");
  if (!candidate) return;
  for (const script of ["[[ a == b ]] x", "[[ ( a == b ]]", "[[ a == b ) ]]", "[[ == a ]]", "[[ -f /x ]]",
    "[[ x =~ a\\.b ]]", "[[ x =~ $r ]]", "[[ x =~ (a) ]]", "[[ x =~ a|b ]]", "[[ a <(b) ]]", "[[ ! ]]", "[[ ( ]]",
    "(( 1 )) x", "echo ((1))", "for i in ((1)); do :; done", "(( $x ))", "(( LINENO ))", "(( a[1] ))", "(( 1 ) )",
    "echo $(( x[1] ))", "echo $(( $x ))", "echo $(( 'a' ))", "echo $(( PIPESTATUS ))", "echo $(( " + "1+".repeat(80) + "1 ))"]) {
    const r = run(candidate, "foo; " + script, 1n);
    assert.deepEqual([r.result.exitCode, dec(r.err), r.calls.length], [2, "sh2: unsupported\n", 0], script);
  }
  // Generated stage D scripts: each runs identically or is rejected before any effect.
  let seed = 0x3a5e1d;
  const rng = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296);
  const pick = a => a[Math.floor(rng() * a.length)];
  const operand = () => pick(["0", "1", "7", "x", "y", "x++", "--y", "(x=3)", "08", "2#11", "0x1f", "9223372036854775807", "z"]);
  const expr = d => d > 2 || rng() < 0.3 ? operand() : `${expr(d + 1)} ${pick(["+", "-", "*", "/", "%", "**", "<<", ">", "==", "!=", "&", "|", "^", "&&", "||", ","])} ${expr(d + 1)}`;
  const word = () => pick(["a", "b", "''", "\"$x\"", "$x", "a*", "\"a*\"", "?", "1", "10"]);
  const prim = () => pick([
    () => `${word()} ${pick(["==", "!=", "=", "<", ">"])} ${word()}`, () => `${word()} ${pick(["-eq", "-ne", "-lt", "-le", "-gt", "-ge"])} ${word()}`,
    () => `${pick(["-z", "-n"])} ${word()}`, () => word(), () => `${word()} =~ ${pick(["^a", "a.", "'a*'", "\"$x\"", "[", "b$"])}`,
  ])();
  const cond = d => { let t = (rng() < 0.2 ? "! " : "") + (d < 2 && rng() < 0.3 ? `( ${cond(d + 1)} )` : prim()); if (d < 2 && rng() < 0.4) t += ` ${pick(["&&", "||"])} ${cond(d + 1)}`; return t; };
  const stmt = () => pick([() => `(( ${expr(0)} ))`, () => `[[ ${cond(0)} ]]`, () => `echo $(( ${expr(0)} )) $?`, () => `x=$(( ${expr(0)} ))`, () => "echo \"$x $y\" $?"])();
  let ran = 0;
  for (let i = 0; i < 400; i++) {
    let s = "x=1; y=2";
    for (let j = 0, n = 1 + Math.floor(rng() * 4); j < n; j++) s += pick(["; ", " && ", " || ", " | "]) + stmt();
    s += "; echo \"$x $y\" $?";
    const fuel = fuels[i % 4];
    const old = run(shipped, s, fuel), cur = run(candidate, s, fuel);
    if (dec(cur.err) === "sh2: unsupported\n") {
      assert.deepEqual([cur.result.exitCode, dec(cur.out), cur.calls.length], [2, "", 0], s);
      continue;
    }
    assert.deepEqual(cur, old, s);
    ran++;
  }
  assert.ok(ran > 300, `generated stage D scripts run: ${ran}`);
});

// Fuel invariance: within the candidate, every fuel gives the same result for the same
// maxWorkUnits, including the limit trip point, host exchanges and unsupported steps.
if (candidate) test("SZ-BC2 S2b work limits trip at one point for every fuel on stage A, B and fuzz corpora", async () => {
  const { loadSet } = await import("../proto/bc/tools/case.mjs");
  const { scripts } = await import("../proto/bc/tools/generate.mjs");
  const file = { kind: "file", size: 1n, mode: 0o644, mtimeMs: 0n, dev: 1n, ino: 2n };
  const exec = (script, fuel, limit) => {
    const { fiber, vfs } = spawn(candidate, script, limit ? [{ name: "maxWorkUnits", value: BigInt(limit) }] : []);
    vfs.mountHost(enc("/m"), 7);
    const calls = [];
    let step = fiber.run(fuel);
    for (let i = 0; i < 200000 && step.tag !== "done"; i++) {
      if (step.tag === "out-of-fuel") { fiber.takeTrace(1 << 16); fiber.takeCoverage(1 << 16); step = fiber.run(fuel); continue; }
      const { epoch, req } = step.val;
      calls.push(req.tag);
      step = fiber.resume(epoch, req.tag === "custom-command" ? { tag: "command-exit", val: 0 }
        : { tag: "fs", val: req.val.ops.map(() => ({ tag: "ok", val: { tag: "info", val: file } })) });
    }
    assert.equal(step.tag, "done", script);
    const { exitCode, status, limitName, env } = step.val;
    return { exitCode, status, limitName, calls, env: env.map(v => dec(v.name) + "=" + dec(v.value)),
      out: dec(fiber.takeStdout(1 << 20)), err: dec(fiber.takeStderr(65536)) };
  };
  const big = "x".repeat(8192), files = n => Array.from({ length: n }, (_, k) => ` -a -f /m/f${k + 1}`).join("");
  const focus = [
    `test '${big}' = '${big}'${files(5)}; echo $?`, `test a = a${files(3)}; echo $?`,
    "a='1+1+1+1+1+1'; echo $((a+1)) \"$(foo)\"", "set --" + " x".repeat(300) + "; echo $#",
    `test '${"y".repeat(4096)}' = '${"y".repeat(4096)}'${files(3)}; echo $?`, "a=4; foo; echo $((a+1)) \"$(foo)\"; set -- a b; echo $#",
    "abcdefghijklmnopqrs".split("").map((c, k) => `${c}='${"bcdefghijklmnopqrst"[k]}+${"bcdefghijklmnopqrst"[k]}'; `).join("") + "t='1+1'; echo $((a+1))",
    "a='1" + "+1".repeat(20000) + "'; echo $((a+1))",
  ];
  const set = new Set([
    ...focus, ...["a", "b"].flatMap(s => loadSet(new URL(`../proto/bc/corpus/hand/${s}.jsonl`, import.meta.url)).map(c => c.script)),
    ...scripts("A", 150).scripts.map(s => s.script), ...scripts("B", 300).scripts.map(s => s.script),
  ]);
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  let tripped = 0;
  for (const script of set) {
    const free = exec(script, fuels.at(-1));
    // The smallest limit that changes nothing, by bisection at the largest fuel.
    let lo = 0, hi = 1 << 22;
    while (hi - lo > 1) { const mid = (lo + hi) >> 1; if (same(exec(script, fuels.at(-1), mid), free)) hi = mid; else lo = mid; }
    // Focus rows sweep about 600 limits; the corpora take samples and the last ticks.
    const stride = focus.includes(script) ? Math.max(1, Math.floor(hi / 600)) : Math.max(1, hi >> 3);
    const limits = new Set([hi - 1, hi, hi + 1]);
    for (let v = 1; v < hi; v += stride) limits.add(v);
    for (const limit of [...limits].filter(v => v > 0)) {
      const want = exec(script, fuels.at(-1), limit);
      if (want.limitName === "maxWorkUnits") tripped++;
      for (const fuel of fuels.slice(0, -1)) assert.deepEqual(exec(script, fuel, limit), want, `${script} @${fuel} limit ${limit}`);
    }
  }
  assert.ok(tripped > set.size, String(tripped));
});

// Review 332: each row on shipped and candidate at fuel 1, 7, 4096 and max (status, streams,
// VFS, trace and coverage). Rejected rows stop before any effect.
if (candidate) test("SZ-BC2 S3a review-332 rows match on both cores or reject first", () => {
  const tree = tail => "abcdefghijklmno".split("").map((c, k) => `${c}='${"bcdefghijklmnop"[k]}+${"bcdefghijklmnop"[k]}'; `).join("") + "p='1+1'; " + tail;
  const lim = (name, value) => [{ name, value }];
  for (const [script, overrides] of [
    ["[[ 'a*b' == 'a*''b' ]]", lim("maxStringLength", 3n)], ["x='a.'; [[ 'a.b' =~ \"${x}b\" ]]", lim("maxStringLength", 3n)],
    ["((  1 + 2  ))", lim("maxStringLength", 5n)], ["(( 1 + = 2 )); echo $?"], ["((1+2)); (( (1) ))"],
    [`big='${"a".repeat(60000)}'; [[ $big =~ a.*b ]]; echo $?`],
    ["false; [[ x && $? == 1 ]]; echo $?"], ["true; [[ '' || $? == 0 ]]; echo $?"], ["false; [[ \"$(exit 7)\" == \"\" && $? == 7 ]]; echo $?"],
    ["false; [[ x && ( $? == 1 || x ) && ! $? == 0 ]]; echo $?"], ["foo; [[ a =~ '(' && $? == 4 ]]; echo $?"],
    [`a='${"\u00e9x".repeat(30000)}'; [[ $a < "$a"y ]]; echo $?; [[ "$a"y < $a ]]; echo $?; [[ "$a"\u00e9 > "$a"x ]]; echo $?`],
  ]) {
    const want = run(shipped, script, fuels.at(-1), undefined, overrides);
    for (const fuel of fuels) assert.deepEqual(run(candidate, script, fuel, undefined, overrides), want, script);
  }
  for (const script of [
    "((echo hi))", "(( (echo hi) ))", "(( ! echo hi ))", "(( echo a && echo b ))", "(( 1 2 ))", "(( a b ))",
    "((  /= 1 +   2 ))", "(( 1\t+\t=\t2 ))", "(( 1 #2 ))", "[[ -n == ]]", "[[ -z == ]]", "[[ -n != ]]", "[[ -z != ]]",
    "[[ -n = ]]", "[[ -z = ]]", "[[ -n -eq ]]", "[[ -z -eq ]]", "[[ -n -ne ]]", "[[ -n -lt ]]", "[[ -n -le ]]", "[[ -n -gt ]]",
    "[[ -n -ge ]]", "[[ -n -nt ]]", "[[ -n -ot ]]", "[[ -n -ef ]]", "[[ -n == && a ]]", "[[ ( -n == ) ]]", "[[ -z == || a ]]", "[[ ! -n == ]]",
    `[[ a =~ ${"a".repeat(129)} ]]`, `[[ a${" && a".repeat(129)} ]]`, `[[ a${" || a".repeat(129)} ]]`,
  ]) {
    run(shipped, "foo; " + script, 1n);
    for (const fuel of fuels) {
      const r = run(candidate, "foo; " + script, fuel);
      assert.deepEqual([r.result.exitCode, dec(r.err), dec(r.out), r.calls.length, r.dirty.length], [2, "sh2: unsupported\n", "", 0, 0], script);
    }
  }
});

// Review 330 round 3: a shared call past one slice (arithmetic, set, test, glob) runs to
// completion after earlier effects, as shipped: status, streams, host calls and VFS changes.
if (candidate) test("SZ-BC2 S2b long shared calls complete after effects on both cores", () => {
  const dir = { kind: "directory", size: 0n, mode: 0o755, mtimeMs: 0n, dev: 1n, ino: 1n };
  const names = Array.from({ length: 400 }, (_, k) => enc("f" + k));
  const exec = (mod, script, fuel) => {
    const { fiber, vfs } = spawn(mod, script);
    vfs.op({ tag: "mkdir", val: { path: enc("/d"), recursive: false, mode: undefined } });
    for (const n of names) vfs.op({ tag: "write-file", val: { path: enc("/d/" + dec(n)), data: new Uint8Array(0), offset: 0n, truncate: true } });
    vfs.takeDirty(); vfs.mountHost(enc("/m"), 7);
    const calls = [];
    let step = fiber.run(fuel);
    for (let i = 0; i < 200000 && step.tag !== "done"; i++) {
      if (step.tag === "out-of-fuel") { fiber.takeTrace(1 << 16); fiber.takeCoverage(1 << 16); step = fiber.run(fuel); continue; }
      const { epoch, req } = step.val;
      calls.push(req.tag);
      if (req.tag === "custom-command") fiber.pushCallData(epoch, "stdout", enc("kept"));
      step = fiber.resume(epoch, req.tag === "custom-command" ? { tag: "command-exit", val: 0 } : { tag: "fs", val: req.val.ops.map(({ tag }) =>
        tag === "read-dir" ? { tag: "ok", val: { tag: "entries", val: names.map(name => ({ name, kind: "file" })) } }
        : tag === "stat" || tag === "lstat" ? { tag: "ok", val: { tag: "info", val: dir } } : { tag: "ok", val: { tag: "none" } }) });
    }
    assert.equal(step.tag, "done", script);
    const { exitCode, status, limitName } = step.val; return { exitCode, status, limitName, calls, dirty: vfs.takeDirty().length, out: dec(fiber.takeStdout(1 << 20)), err: dec(fiber.takeStderr(65536)) };
  };
  const xs = " x".repeat(300), long = "1" + "+1".repeat(2000), big = "x".repeat(32768);
  for (const script of [
    `echo before; set --${" x".repeat(256)}; echo $#`, `a='${long}'; echo before; echo $((a+1))`, `echo before; test '${big}' = '${big}'; echo $?`,
    "echo before; x='/d/*'; echo $x", names.map((_, k) => `v${k}=1; `).join("") + "set", `x='${"a".repeat(70000)}'; set`,
    `foo; set --${xs}; echo $#`, `a='${long}'; echo "$(foo)" $((a+1))`, `foo | set --${xs}; echo $?`, `touch /f; set --${xs}; echo $#`, "x='/m/*'; echo $x",
    ...["(( a + 1 ))", "[[ a -eq 0 ]]", "echo $(( a + 1 ))", "[[ a > b ]]"].map(t => "echo before; foo; " + "abcdefghijklmno".split("").map((c, k) => `${c}='${"bcdefghijklmnop"[k]}+${"bcdefghijklmnop"[k]}'; `).join("") + "p='1+1'; " + t + "; echo $?"),
    `echo before; foo; big='${"a".repeat(2000)}'; [[ $big == *a*a*a*a*a*b ]]; echo $?`,
  ]) {
    const want = exec(shipped, script, fuels.at(-1));
    assert.equal(want.exitCode, 0, script);
    for (const fuel of fuels) assert.deepEqual(exec(candidate, script, fuel), want, `${script.slice(0, 60)} @${fuel}`);
  }
});
