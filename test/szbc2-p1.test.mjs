// SZ-BC2 S9 P1 differential tests: test-commands dispatch (__regex, __glob, __printf,
// __strftime, __hash, __base64, __out, __err, __exit, __spin, __cov) and lookup/coverage
// order, shipped kernel-test vs candidate (SZBC2_CORE = --features bc2,test-commands core).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = p => new WebAssembly.Module(readFileSync(p));
const shipped = load(new URL("../dist/test/js/kernel-test/kernel-test.core.wasm", import.meta.url));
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
    customCommands: opts.customCommands ?? [],
    env: [],
    defaultLayout: false,
    trace: false,
    coverage: Boolean(opts.coverage),
  });
  const fiber = engine.Fiber.spawn(shell, undefined, {
    script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false,
  });
  if (opts.stdin !== undefined) fiber.writeStdin(enc(opts.stdin), true);
  const cov = [];
  let step = fiber.run(fuel), spin = false;
  for (let i = 0; i < 4000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") {
      if (opts.stopAfterYields && i + 1 >= opts.stopAfterYields) { spin = true; break; }
      if (opts.coverage) cov.push(...fiber.takeCoverage(4096));
      step = fiber.run(fuel);
      continue;
    }
    assert.equal(step.tag, "host-call");
    step = fiber.resume(step.val.epoch, { tag: "command-exit", val: 0 });
  }
  if (!spin) assert.equal(step.tag, "done", script);
  if (opts.coverage) cov.push(...fiber.takeCoverage(4096));
  const r = spin
    ? { spin: true, out: dec(fiber.takeStdout(65536)), err: dec(fiber.takeStderr(65536)) }
    : {
      exit: step.val.exitCode,
      status: step.val.status,
      limit: step.val.limitName,
      out: dec(fiber.takeStdout(65536)),
      err: dec(fiber.takeStderr(65536)),
      ...(opts.coverage ? { cov } : {}),
    };
  if (spin) fiber.cancel("aborted");
  fiber[Symbol.dispose]?.();
  vfs[Symbol.dispose]?.();
  return r;
}

function compare(script, expectedExit, opts = {}) {
  const want = exec(shipped, script, fuels.at(-1), opts);
  if (expectedExit !== undefined) assert.equal(want.exit, expectedExit, script);
  if (!candidate) return want;
  for (const fuel of fuels) {
    const got = exec(candidate, script, fuel, opts);
    assert.deepEqual(got, want, `${script} @ fuel=${fuel}`);
  }
  return want;
}

test("p1 test-commands: __regex, __glob, __printf, __strftime, __hash, __base64", () => {
  const r1 = compare("__regex ere - 'foo[0-9]+'", 0, { stdin: "bar\nfoo42\n" });
  assert.equal(r1.out, "foo42\n");
  compare("__regex ere - '['", 2, { stdin: "x\n" });
  const r2 = compare("__glob match e '+(a|b)' 'abba'", 0);
  assert.equal(r2.out, "match\n");
  const r3 = compare("__glob globstar-check - '**/**/**/**/**/**'", 126);
  assert.equal(r3.status, "limit-exceeded");
  const r4 = compare("__printf '%s:%03d\\n' ok 7", 0);
  assert.equal(r4.out, "ok:007\n");
  const r5 = compare("__strftime 0 '%Y-%m-%d' 'UTC'", 0);
  assert.equal(r5.out, "1970-01-01\n");
  const r6 = compare("__hash md5 -", 0, { stdin: "abc" });
  assert.equal(r6.out, "900150983cd24fb0d6963f7d28e17f72  -\n");
  const r7 = compare("__base64 encode 76", 0, { stdin: "hello" });
  assert.equal(r7.out, "aGVsbG8=\n");
});

test("p1 test-commands: __out, __err, __exit, __spin, __cov", () => {
  assert.equal(compare("__out 4", 0).out, "aaaa");
  assert.equal(compare("__err 3", 0).err, "aaa");
  assert.equal(compare("__exit 42; __out 2", 42).out, "");
  assert.equal(compare("__cov 5", 0, { coverage: true }).exit, 0);
  const spinWant = exec(shipped, "__spin", 4096n, { stopAfterYields: 3 });
  assert.equal(spinWant.spin, true);
  if (candidate) {
    for (const fuel of fuels) {
      assert.deepEqual(exec(candidate, "__spin", fuel, { stopAfterYields: 3 }), spinWant);
    }
  }
});

test("p1 lookup order: wrapper, builtin, query, function shadow, unknown", () => {
  const cmdRes = compare("command __out 4", 0, { coverage: true });
  assert.equal(cmdRes.out, "aaaa");
  assert.ok(cmdRes.cov.length >= 2);
  const missRes = compare("command __does_not_exist 4", 127, { coverage: true });
  assert.deepEqual(cmdRes.cov, missRes.cov);
  const bRes = compare("builtin __out 4", 1);
  assert.match(bRes.err, /not a shell builtin/);
  compare("command -v __out", 1);
  compare("__does_not_exist", 127);
  const fnRes = compare("__out() { echo fn; }; __out 4", 0);
  assert.equal(fnRes.out, "fn\n");
});

test("p1 custom command precedence over test command", () => {
  const want = exec(shipped, "__out 4", fuels.at(-1), { customCommands: ["__out"] });
  assert.equal(want.exit, 0);
  if (candidate) {
    for (const fuel of fuels) {
      assert.deepEqual(exec(candidate, "__out 4", fuel, { customCommands: ["__out"] }), want);
    }
  }
});
