// SZ-BC2 S7a differential tests: shell builtin dispatch, shipped vs candidate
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
    env: [],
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

test("S7a builtin dispatch matches on shipped and candidate across fuels", () => {
  const rows = [
    ["shopt extglob; echo $?; shopt -s extglob; shopt -q extglob; echo $?; shopt -p extglob", 0, "extglob\t\toff\n1\n0\nshopt -s extglob\n"],
    ["shopt -s nocasematch; [[ A == a ]]; echo $?; shopt -u nocasematch; [[ A == a ]]; echo $?", 0, "0\n1\n"],
    ["shopt -o nounset; echo $?; shopt -s -o nounset; shopt -qo nounset; echo $?", 0, "nounset\t\toff\n1\n0\n"],
    ["shopt -s badopt; echo $?", 0, "1\n"],
    ["set -- a b c; shift 2; echo $1 $#; shift 5; echo $?; wait; echo $?", 0, "c 1\n1\n0\n"],
    ["cd /; cd -; echo $?; cd /nonexist; echo $?", 0, "/\n0\n1\n"],
    ["pushd /; dirs -l; dirs -v; popd; pushd /nonexist; echo $?", 0, "/ /\n/ /\n 0  /\n 1  /\n/\n1\n"],
    ["let 'a=2+3' 'a*=2'; echo $a $?; let 0; echo $?; let; echo $?; let --; echo $?; let '1/0'; echo $?", 0, "10 0\n1\n1\n1\n1\n"],
    ["getopts 'ab:' opt -a -b val rest; echo $opt $OPTIND; getopts 'ab:' opt -a -b val rest; echo $opt $OPTARG $OPTIND", 0, "a 2\nb val 4\n"],
    ["getopts ':a:' opt -a; echo $opt $OPTARG; getopts 'a:' opt -a; echo $opt", 0, ": a\n?\n"],
    ["while read line; do echo \"[$line]\"; done <<< $'a\\nb\\nc'", 0, "[a]\n[b]\n[c]\n"],
    ["read -r a b <<< 'hello world foo'; echo \"$a|$b\"", 0, "hello|world foo\n"],
    ["mapfile -t arr <<< $'x\\ny\\nz'; echo \"${arr[@]}\" ${#arr[@]}", 0, "x y z 3\n"],
    ["readarray -t arr <<< $'p\\nq'; echo \"${arr[@]}\" ${#arr[@]}", 0, "p q 2\n"],
    ["f() { echo hi; echo bye; }; type f; type -t f; type -p f; echo $?", 0, "f is a function\nf () \n{ \n    echo hi; echo bye\n}\nfunction\n0\n"],
    ["type echo; type -t cd; type -t if; type -t nope; echo $?", 0, "echo is a shell builtin\nbuiltin\nkeyword\n1\n"],
    ["f() { echo fn; }; command -v f; command -V f; command -v echo; command -V echo; command -v if", 0, "f\nf is a function\necho\necho is a shell builtin\nif\n"],
    ["command -p echo hi; command -- echo ok; command; echo $?", 0, "hi\nok\n0\n"],
    ["builtin echo hi; builtin pwd; builtin ls; echo $?; builtin; echo $?", 0, "hi\n/\n1\n0\n"],
    ["command builtin command -v echo; command -p builtin echo ok", 0, "echo\nok\n"],
    ["f() { command return 7; echo no; }; f; echo $?; g() { builtin return 9; echo no; }; g; echo $?", 0, "7\n9\n"],
    ["help -s cd; help bogus; echo $?; help -z; echo $?", 0, "cd: cd [-L|-P] [dir]\n1\n2\n"],
    ["declare; typeset; export; export -p; readonly; readonly -p; echo $?", 0, "?=0\n0\n"],
    ["declare -p; echo $?; declare -z; echo $?; typeset -p x; echo $?", 0, "0\n2\n1\n"],
    ["local; echo $?", 0, "1\n"],
    ["set -o; set +o", 0, undefined],
    ["f() { echo -n .; f; }; f", 126, ".....", { overrides: [{ name: "maxCallDepth", value: 5n }] }],
    ["f() { echo -n .; f; }; f", 126, ".".repeat(50), { overrides: [{ name: "maxCallDepth", value: 50n }] }],
  ];
  for (const [s, st, out, opts] of rows) compare(s, st, out, opts);
});

test("S7a rejects unmodelled wrappers and unsafe combos before any side effect", () => {
  if (!candidate) return;
  const rejected = [
    "echo pre; command eval 'echo x'",
    "echo pre; builtin eval 'echo x'",
    "foo; command source f",
    "foo; x=eval; command $x hi",
    "echo pre; builtin 'echo' hi",
    "echo pre; shopt -s -o noclobber",
    "echo pre; cd /dev; echo x > null",
    "a=1; declare -n ref=a; echo $ref",
    "a=1; declare -n ref=a; ref=2; echo $a",
    "declare -n ref=missing; echo $ref",
    "a=1; declare -n r1=a; declare -n r2=r1; echo $r2",
    "arr=(1 2 3); declare -n ref=arr; echo $ref",
    "a=1; export -n ref=a; echo $ref",
    "a=1; readonly -n ref=a; echo $ref",
    "a=1; declare -nx ref=a; echo $ref",
    "a=1; declare -nr ref=a; echo $ref; ref=2; echo $?",
    "a=1; declare -p -n ref=a",
    "a=1; declare -pn ref=a",
    "a=1; declare -np ref=a",
    "a=1; export -p -n ref=a",
    "a=1; readonly -p -n ref=a",
    "a=1; export -p '-n' ref=a",
    "a=1; declare +n ref=a",
    "a=1; export +n ref=a",
    "a=1; readonly +n ref=a",
    "a=1; export -z ref=a",
    "a=1; export -i -p ref=a",
    "a=1; readonly -r -p ref=a",
    "a=1; declare -n",
  ];
  for (const fuel of fuels) {
    for (const s of rejected) {
      const r = exec(candidate, s, fuel);
      assert.deepEqual([r.exit, r.status, r.out, r.err, r.calls, r.dirty], [2, "completed", "", "sh2: unsupported\n", [], 0], s);
    }
  }
});

test("S7a coverage IDs and order match shipped across builtins and wrappers", () => {
  if (!candidate) return;
  for (const s of [
    "command echo hi", "builtin echo hi", "command builtin echo hi", "command -v echo",
    "type echo", "help -s cd", "shopt extglob", "cd /", "let 1", "getopts 'a' opt -a",
    "read x <<< hi", "declare", "declare -p", "set -o", "builtin nope", "command", "builtin",
  ]) {
    assert.deepEqual(exec(candidate, s, 4096n, { coverage: true }).cov, exec(shipped, s, 4096n, { coverage: true }).cov, s);
  }
});

test("S7a long read loop completes beyond 255 ticks across fuels", () => {
  const lines = Array.from({ length: 120 }, (_, i) => `l${i}`).join("\\n");
  const script = `n=0; while read x; do n=$((n+1)); done <<< $'${lines}'; echo $n`;
  compare(script, 0, "120\n");
});
