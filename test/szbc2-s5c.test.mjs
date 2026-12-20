// S5c differential tests (shipped vs candidate) and random fuzz for command substitutions and backquotes.
// Run with SZBC2_CORE pointing to the unbundled private --features bc2 core.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = path => new WebAssembly.Module(readFileSync(path));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];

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
  const fiber = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false });
  const calls = [];
  let step = fiber.run(fuel);
  for (let i = 0; i < 100000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") { step = fiber.run(fuel); continue; }
    calls.push(step.val.req.tag);
    step = fiber.resume(step.val.epoch, { tag: "command-exit", val: 0 });
  }
  assert.equal(step.tag, "done", script);
  const out = {
    exit: step.val.exitCode, status: step.val.status, limit: step.val.limitName, calls, dirty: vfs.takeDirty().length,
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
    if (allowUnsup && cur.stderr === "sh2: unsupported\n") {
      assert.deepEqual([cur.exit, cur.stdout, cur.calls.length, cur.dirty], [2, "", 0, 0], script);
      unsup = true;
    } else assert.deepEqual(cur, base, `cand @${fuel}: ${script}`);
  }
  return unsup;
}

const exact = [
  "echo $(echo a  b) x$(printf 'a\\n\\nb\\n\\n')y; echo a $(true) b; echo \"a$(echo)b\" a$(echo)b; echo $(echo -n '')x",
  "touch a1 a2; echo $(echo 'a*') \"$(echo 'a*')\" `echo 'a?'`; for i in $(echo 1 2) `echo 3`; do echo $i; done",
  "echo `echo a` \"`echo b`\"`echo c`; x=`echo a  b`; echo \"$x\" `echo \"a  b\"` \"`echo \"a  b\"`\"; echo ``x \"``\"y",
  "x=1; echo `echo \\$x` `echo \\`echo n\\`` \"`echo \\\"q\\\"`\" `echo \\\"q\\\"` `echo \\\\\\\\` `echo '\\n'` `printf 'a\\tb'`",
  "echo `echo $(echo m)` $(echo `echo n`) $(echo `echo \\`echo deep\\``) \"$(echo \"$(echo \"$(echo i)\")\")\"",
  "echo `echo a;\necho b` `cat <<E\nx\nE\n` `(echo sub)` `{ echo grp; }` `echo a # c` `echo é`ü",
  "cat <<E\na `echo b` $(echo c)\nE\ncat <<< `echo hs`; [[ `echo a` == a ]] && echo y; [[ $(echo b) == \"`echo b`\" ]] && echo z",
  "case `echo a` in a) echo A;; esac; case $(echo b) in b) echo B;; esac; x=1; echo $(x=2; echo $x) $x",
  "echo $(exit 3) $?; x=`exit 4`; echo $?; echo `exit 5`$?; echo $(false) $?; v=`false`; echo $?",
  "x=$(false) y=$(true); echo $?; x=$(true) y=$(false); echo $?; echo $(echo a; exit 3; echo no) $?",
  "IFS=x; echo $(echo axbxc) \"$(echo axb)\"; IFS=; echo $(echo 'a b'); IFS=' '; set -- $(echo p q); echo $# $2",
  "echo $(echo $((1/0))) after; echo $?; x=$(echo $((1/0))); echo $? \"$x\"; echo `echo $((1/0))` z",
  "echo x > f; echo $(cat < f) \"`cat <f`\"; echo $(echo a > o) \"$(echo b >> o)\"; cat o; echo $(cat < f > g); cat g",
  "x=$(cat < /nofile); echo $? \"$x\"; echo $(echo a > /nodir/x; echo $?) $?; echo $(echo a 2> e); cat e",
  "echo $(cat <<E\nhd\nE\n); y=$(cat <<< \"$(echo in)\"); echo $y; echo $(echo a; echo b > o; echo c); cat o",
  "echo $(echo a > o) | cat; cat o; for i in 1 2; do echo $(echo $i >> o); done; cat o; echo $(echo a >o )",
  "f(){ echo fn$1; }; echo $(f 1) `f 2`; echo $(f > o); cat o; echo $({ echo g; } > o); cat o; echo $(if true; then echo t; fi > o); cat o",
  "echo $(foo) `foo` \"$(foo)\"; echo $(echo abc | cat | cat); echo in | echo $(cat); echo $(cat) <<< in",
  "echo $(for i in 1 2; do echo $i; done) `while false; do :; done; echo w`; echo `echo a` > o; cat o",
  "readonly r=1; echo $(r=2; echo in) after", "echo pre; `echo ls`", "echo `echo )`", "echo `", "echo pre; cat <(echo a)",
  "echo pre; echo x > >(cat)", "echo pre; echo $(echo $(echo $(echo $(echo d))))", "echo $(echo `echo `)",
  "echo pre; cat <<E\na `echo \\$b`\nE", "echo `echo a\\\nb`", "x=1; echo ${x:-`echo d`}",
];

test("SZ-BC2 S5c command substitutions and backquotes match on both cores at each fuel", () => {
  let unsup = 0;
  for (const s of exact) unsup += diff(s, [], true);
  // Only the stated rejections: a command name, an unclosed or malformed body, output process substitution,
  // a fourth level, a backslash in a here-doc backquote, a continued backquote line, and a backquote inside
  // a braced expansion (`readonly` is admitted after S5a; input process substitution after S5c-2).
  if (candidate) assert.equal(unsup, 8);
});

// A body opening a command with a redirect is rejected before any effect in every context, except the
// unquoted plain-target `$(< file)` shorthand that S5c-2 models.
const shorthand = [
  "echo content > f; echo $(< f) $(<f) $( < f ) \"$(< f)\"", "echo content > f; x=$( < f ); echo \"[$x]\" $?",
  "echo content > f; echo $(< f)g; echo a$(< f)b", "echo content > f; [[ $(< f) == content ]] && echo y",
  "echo content > f; cat <<E\n$(< f)\nE", "echo content > f; cat <<< $(< f)", "echo content > f; echo $(echo $(< f))",
  "echo content > f; echo `< f` ` < f `", "echo content > f; cat $(< f)", "echo $(< /nofile); echo $?", "echo $(< f) $(< f)",
  "echo content > f; for i in $(< f); do echo $i; done", "echo c > f; echo $(0< f) $(2>e < f) $(echo a; < f) $(> o)",
  "echo c > f; echo \"`< f`\" $(< f cat) $(x=1 < f) $({ < f; })",
];

test("SZ-BC2 S5c a substitution body opening with a redirect is rejected before effects", () => {
  const unsup = shorthand.flatMap((s, k) => diff(s, [], true) ? [k] : []);
  if (candidate) assert.deepEqual(unsup, [7, 12, 13]);
});

test("SZ-BC2 S5c just-bash oracle rows replay on both cores at each fuel", () => {
  const [c, snap] = ["case", "snap"].map(k => JSON.parse(readFileSync(new URL(`./cases/szbc2-s5c/subst.${k}.json`, import.meta.url))));
  c.steps.forEach((step, k) => {
    assert.equal(diff(step.script), false);
    const r = exec(shipped, step.script, fuels.at(-1));
    assert.deepEqual([r.exit, r.stdout], [snap.steps[k].exitCode, snap.steps[k].stdout], step.script);
  });
});

test("SZ-BC2 S5c limits trip at the same point on both cores", () => {
  const s = "echo pre; echo $(echo a; echo b) `echo c`; x=\"$(echo a \"$(echo b `echo c`)\")\"; echo \"$x\" post";
  for (const value of [0n, 1n, 2n, 3n]) diff(s, [{ name: "maxSubstitutionDepth", value }]);
  for (const value of [1n, 2n, 3n, 4n, 5n, 6n, 8n]) diff(s, [{ name: "maxCommandCount", value }]);
  for (const value of [3n, 6n, 9n, 20n]) diff("echo $(echo abcdefgh) `echo 12345678`; echo post", [{ name: "maxStringLength", value }]);
  for (const value of [2n, 5n, 12n]) diff("echo $(echo abcdefgh) `echo 12345678`; echo post", [{ name: "maxOutputSize", value }]);
});

// Captured text of an unquoted substitution obeys maxStringLength (UTF-16 units) at N-1, N and N+1, and
// nothing runs after the limit trips. Every case keeps literal words <= N-1 so the capture itself trips.
const capLimit = [
  ["echo $(echo ab cd ef)", 8], ["echo `echo ab cd ef`", 8], ["for i in $(echo ab cd ef); do echo $i; done", 8],
  ["echo $(echo -n abc; echo -n def)", 6], ["echo $(echo -n ééé; echo -n ééé)", 6], ["echo $(echo -n 😀😀; echo -n 😀)", 6],
  ["echo $(echo -n '   '; echo -n '   ')", 6], ["echo 123$(echo 45 67)", 5],
  ["echo $(echo -n €€€; echo -n €€€)", 6], ["echo $(echo ab; echo cd) > f", 5],
  ["echo $(echo ab; echo cd; echo ef) $(echo post > f)", 8], ["for i in $(echo ab; echo cd; echo ef); do echo $i > f; done", 8],
  ["echo `echo ab; echo cd; echo ef` `echo post > f`", 8], ["echo pre; echo $(echo ab; echo cd; echo; echo)", 5],
  ["echo $(echo $(echo ab cd ef))", 8], ["for i in `echo ab cd ef`; do echo $i > f; done", 8],
  ["echo $(echo -n abcd; echo -n efgh; echo -n ijkl; echo -n mnop)", 16],
];

test("SZ-BC2 S5c captured output of unquoted substitutions obeys maxStringLength", () => {
  for (const [s, n] of capLimit) {
    for (const value of [n - 1, n, n + 1]) diff(s, [{ name: "maxStringLength", value: BigInt(value) }]);
    const r = exec(shipped, s, fuels.at(-1), [{ name: "maxStringLength", value: BigInt(n - 1) }]);
    assert.deepEqual([r.exit, r.limit, r.dirty, r.stdout.replace("pre\n", "")], [126, "maxStringLength", 0, ""], s);
  }
  diff("echo $(echo -n abcd; echo -n efgh; echo -n ijkl; echo -n mnop)", [{ name: "maxStringLength", value: 4n }]);
});

test("SZ-BC2 S5c long substitution runs complete at each fuel", () => {
  diff("n=0; while [ $n -lt 120 ]; do n=$(echo $((n+1))); done; echo $n `printf '%0300d' 0 | wc -c`");
  diff(`x="$(printf '%05000d' 0)"; echo \${#x} $(echo "$x" | wc -c)`);
});

test("SZ-BC2 S5c random substitution fuzz matches or rejects before effects", () => {
  let seed = 0x5c5c;
  const rnd = n => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) % n;
  const pick = a => a[rnd(a.length)];
  const leaf = () => pick(["echo a b", "printf 'x\\n\\n'", "true", "false", "exit 2", "echo 'a*'", "cat o", "echo q > o",
    "foo", "echo $?", "echo -n", "printf ' a  b '", "x=3", "echo $x", "cat <<< hs"]);
  const body = d => d > 1 || rnd(3) ? leaf() : `${leaf()}; echo ${subst(d + 1)}`;
  const subst = d => {
    const b = body(d);
    switch (rnd(4)) {
      case 0: return `\`${b.replaceAll("\\", "\\\\").replaceAll("`", "\\`").replaceAll("$", "\\$")}\``;
      case 1: return `"$(${b})"`;
      default: return `$(${b})`;
    }
  };
  const stmt = () => {
    switch (rnd(7)) {
      case 0: return `x=${subst(0)}`;
      case 1: return `for i in ${subst(0)} z; do echo "[$i]"; done`;
      case 2: return `[[ ${subst(0)} == ${pick(["a", "x", "''"])} ]]; echo $?`;
      case 3: return `case ${subst(0)} in a*) echo A;; *) echo O;; esac`;
      case 4: return `cat <<< ${subst(0)}`;
      default: return `echo ${subst(0)} ${pick(["", "$?", subst(0)])}`;
    }
  };
  let ran = 0;
  for (let i = 0; i < 300; i++) {
    const s = "touch a1 a2; " + [0, 1, 2].map(() => stmt() + pick(["; ", "\n"])).join("") + "echo $? \"$x\"";
    if (!diff(s, [{ name: "maxCommandCount", value: 60n }], true)) ran++;
  }
  if (candidate) assert.ok(ran > 200, `${ran} executed`);
});
