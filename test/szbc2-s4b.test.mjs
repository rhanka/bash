// S4b differential tests (shipped vs candidate) and random fuzz for groups, subshells, here-docs and here-strings.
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
  assert.equal(step.tag, "done");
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
  "{ echo a; echo b; }; echo $?; { false; }; echo $?; { x=1; }; echo $x; { }; ( ); echo $?",
  "( x=1; echo in $x ); echo out \"${x:-u}\" $?; (exit 3); echo $?; ( echo a; exit 4; echo no ); echo $?; ( exit 300 ); echo $?",
  "( echo a ) | cat; echo a | ( cat; echo b ); { echo a; } | cat; ! ( false ); echo $?; ! { true; }; echo $?",
  "x=$( (echo a; exit 3) ); echo \"$x\" $?; echo \"$( ( echo in ) )\" \"$( { echo g; } )\"; ( set -- a b; echo $# ); echo $#",
  "for i in a b; do ( echo $i; exit 1 ); done; echo $?; while ( false ); do echo no; done; echo $?; ( foo ); echo $?",
  "{ echo a; ( echo b; { echo c; } ) ; }; ( echo a > f ); cat f; (\necho a\n)\n{\necho a\n}\n(echo a;)",
  "true && ( echo y ); false || { echo a; echo b; }; false && { echo a; }; echo $?; true && if false; then :; else echo e; fi && echo t",
  "false || while false; do :; done && echo w; true && for i in 1 2; do echo $i; done || echo n; true && { false || ( echo d && exit 3 ); }; echo $?",
  "(", "( echo a", "{ echo a", "{", "echo a; (", "true && { echo a", "( ( echo a ) )",
  "cat <<EOF\na $x \"q\" \\$x \\\\ \\\" \\a '$x'\nb\\\nc\nEOF",
  "x=1; cat <<EOF\n$x ${x} \"$x\" ${u:-d} $(echo s)\nEOF\ncat <<\"EOF\"\n$x \\$\nEOF\ncat <<'E-1'\n$x\nE-1",
  "cat <<-'EOF'\n\t\ta\tb\n\tEOF\nx='\tv'; cat <<-EOF\n$x\n\t\t\n\tEO\n\t\tEOF",
  "cat <<EOF | cat\na\nEOF\ncat <<EOF && echo ok\nb\nEOF\ncat <<EOF || echo n\nc\nEOF\n( cat <<EOF )\nd\nEOF",
  "if true; then\n  cat <<EOF\n  in body\nEOF\nfi\ncat 0<<EOF >f\nz\nEOF\ncat f; cat << EOF\nsp\nEOF\n  cat <<EOF\n    ind\n  EOF\nEOF",
  "cat <<A <<B\na\nA\nb\nB\ncat <<'A' <<\"B\"\na $x\nA\nb $x\nB\ncat <<EOF\nEOF\necho $? # <<X\ncat <<EOF # c\nx\nEOF",
  "cat <<< 'a b'; cat <<<\"$x\"y; x=2; cat <<< $x; cat <<<*; cat <<< \"$(echo s)\"; cat <<< ${u:-a}\"\"",
  "cat <<EOF; echo x\nb\nEOF", "{ cat <<EOF; }\na\nEOF", "cat <<EOF\nlast",
  "cat <<(x", "cat <<-", "cat <<< ;", "(<<EOF\n it's\nEOF", "{ cat <<A <<B\nx\nA\ny\nB", "(cat <<-EOF\n\tx\n\t\tEOF",
];

test("SZ-BC2 S4b compounds, here-docs and here-strings match on both cores at each fuel", () => {
  let unsup = 0;
  for (const s of exact) unsup += diff(s, [], true);
  // Only the stated rejections: `;`-terminated here-docs (EOF-terminated ones match in S4c).
  if (candidate) assert.equal(unsup, 2);
});

test("SZ-BC2 S4b limits trip at the same point on both cores", () => {
  const s = "{ echo a; }; ( echo b; { echo c; } ); cat <<EOF\nd $(echo e)\nEOF\ncat <<< f";
  for (const value of [1n, 2n, 3n, 4n, 5n, 6n, 8n, 10n]) diff(s, [{ name: "maxCommandCount", value }]);
  for (const value of [3n, 4n, 5n]) diff("cat <<< ab; cat <<EOF\nabc\nEOF", [{ name: "maxInputBytes", value }]);
  for (const value of [2n, 4n]) diff("cat <<EOF\nabc\nEOF", [{ name: "maxHeredocSize", value }], true);
});

test("SZ-BC2 S4b random compound and here-doc fuzz matches or rejects before effects", () => {
  let seed = 0x4b5;
  const rnd = n => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) % n;
  const pick = a => a[rnd(a.length)];
  const leaf = () => pick(["echo a", "true", "false", "x=1", "echo $x", "(exit 2)", "foo", "cat <<< \"$x z\"", "echo \"$?\""]);
  const gen = d => {
    if (d > 2) return leaf();
    switch (rnd(8)) {
      case 0: return `{ ${gen(d + 1)}; ${gen(d + 1)}; }`;
      case 1: return `( ${gen(d + 1)}; ${gen(d + 1)} )`;
      case 2: return `${gen(d + 1)} ${pick(["&&", "||", "|"])} ${gen(d + 1)}`;
      case 3: return d ? leaf() : `! ${gen(d + 1)}`;
      case 4: return `if ${gen(d + 1)}; then ${gen(d + 1)}; fi`;
      default: return leaf();
    }
  };
  const doc = () => pick(["cat <<EOF\n$x $(echo s) \\$y\nEOF", "cat <<-'E'\n\t$x\n\tE", "cat <<A <<B\na\nA\nb\nB"]);
  let ran = 0;
  for (let i = 0; i < 300; i++) {
    // A body ends its line: a statement after a closing delimiter starts on the next line.
    const sep = pick(["; ", "\n"]);
    const s = [0, 1, 2].map(() => (rnd(4) === 0 ? doc() + "\n" : gen(0) + sep)).join("");
    if (!diff(s, [], true)) ran++;
  }
  if (candidate) assert.ok(ran > 200, `${ran} executed`);
});
