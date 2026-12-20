// SZ-BC2 S7c differential tests: complete/compgen/compopt and history builtins,
// shipped vs candidate (SZBC2_CORE) at fuels 1/7/4096/max.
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
  for (const [p, d] of Object.entries(opts.files ?? {})) {
    const dir = p.slice(0, p.lastIndexOf("/")) || "/";
    if (dir !== "/") vfs.op({ tag: "mkdir", val: { path: enc(dir), recursive: true } });
    vfs.op({ tag: "write-file", val: { path: enc(p), data: enc(d), offset: undefined, truncate: true, mode: undefined, mtimeMs: undefined } });
  }
  const shell = engine.Shell.create(vfs, {
    limits: { profile: "contain", overrides: [] }, grants: { customCommands: true, hostFs: true },
    ...(opts.commands ? { commands: opts.commands } : {}), customCommands: ["foo"],
    env: [], defaultLayout: false, trace: false, coverage: Boolean(opts.coverage),
  });
  const fiber = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false });
  const calls = [], cov = [];
  let step = fiber.run(fuel);
  for (let i = 0; i < 40000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") { if (opts.coverage) cov.push(...fiber.takeCoverage(4096)); step = fiber.run(fuel); continue; }
    assert.equal(step.tag, "host-call");
    calls.push(step.val.req.tag);
    assert.equal(step.val.req.tag, "custom-command");
    step = fiber.resume(step.val.epoch, { tag: "command-exit", val: 0 });
  }
  assert.equal(step.tag, "done");
  if (opts.coverage) cov.push(...fiber.takeCoverage(4096));
  const r = {
    exit: step.val.exitCode, status: step.val.status, calls, dirty: vfs.takeDirty().length,
    env: step.val.env.map(v => `${dec(v.name)}=${dec(v.value)}`),
    out: dec(fiber.takeStdout(65536)), err: dec(fiber.takeStderr(65536)),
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

test("S7c history, complete, and compopt match across fuels", () => {
  for (const [s, st, out] of [
    ["history; echo rc:$?", 0, "rc:0\n"],
    ["BASH_HISTORY='[\"one\",\"two\",\"three\"]'; history; echo ---; history 2; echo ---; history 0", 0, "    1  one\n    2  two\n    3  three\n---\n    2  two\n    3  three\n---\n"],
    ["BASH_HISTORY='[\"a\",\"b\"]'; history -c; echo \"[$BASH_HISTORY]\"; history", 0, "[[]]\n"],
    ["BASH_HISTORY='null'; history; echo rc:$?", 0, "rc:1\n"],
    ["BASH_HISTORY='\"ab\"'; history", 0, "    1  a\n    2  b\n"],
    ["BASH_HISTORY='[\"x\"]'; command history; builtin history --help >/dev/null; echo rc:$?", 0, "    1  x\nrc:0\n"],
    ["BASH_HISTORY='[\"one\",\"two\"]'; history -- -c; history -awrnpdsc 1", 0, "    1  one\n    2  two\n    1  one\n    2  two\n"],
    ["BASH_HISTORY='[\"\\ud83d\\ude00\"]'; history", 0, "    1  😀\n"],
    ["complete -W 'a b' -o nospace -A file -A dir -F fn cmd1; complete -p cmd1", 0, "complete -o nospace -A file -A dir -W 'a b' -F fn cmd1\n"],
    ["complete -W x c1; complete -W y c2; complete -r c1; complete -p c1; echo rc:$?; complete -p", 0, "rc:1\ncomplete -W y c2\n"],
    ["complete -D -W def; complete -p; complete -r; complete -p", 0, "complete -W def -D\n"],
    ["complete -W x -p; complete -F; echo rc:$?; complete -o bogus x; echo rc:$?", 0, "rc:2\nrc:2\n"],
    ["complete -W outer out; (complete -W inner in; complete -p in); complete -p in; echo rc:$?; complete -W pipe p1 | cat; complete -p p1; x=$(complete -W sub s1; complete -p s1); echo \"[$x]\"; complete -p s1; complete -p out", 0, "complete -W inner in\nrc:1\ncomplete -W pipe p1\n[complete -W sub s1]\ncomplete -W sub s1\ncomplete -W outer out\n"],
    ["compopt -o nospace -o nospace nc; complete -p nc; compopt -o bashdefault nc; compopt +o nospace nc; complete -p nc", 0, "complete -o nospace nc\ncomplete -o bashdefault nc\n"],
    ["compopt; echo rc:$?; compopt -o; echo rc:$?; compopt -o bad x; echo rc:$?", 0, "rc:1\nrc:2\nrc:2\n"],
    ["complete -o nospace -o bashdefault -o nospace d; compopt +o plusdirs d; complete -p d; complete -W x -- -p; complete -p -- -p", 0, "complete -o nospace -o bashdefault d\ncomplete -W x -- -p\n"],
    ["(complete -D -W sub; complete -p); complete -p", 0, "complete -W sub -D\n"],
  ]) compare(s, st, out);
  compare("history; echo rc:$?", 0, "rc:127\n", { commands: ["echo"] });
});
test("S7c compgen actions, files, wordlists, -F, -C, and B1-B5 match across fuels", () => {
  const files = { "/w/a.txt": "A", "/w/b.txt": "B", "/w/sub/k": "" };
  for (const [s, st, out, opts] of [
    ["cd /w; compgen -f -- a; echo ---; compgen -d; echo ---; compgen -o dirnames -o default -- b", 0, "a.txt\n---\nsub\n---\nb.txt\n", { files }],
    ["MY_V=1; export MY_EX=2; myfn() { :; }; BASH_ALIAS_myal=x; compgen -A variable -- MY_; echo ---; compgen -A export -- MY_; echo ---; compgen -A function -- my; echo ---; compgen -A alias -- my; echo ---; compgen -A user", 0, "MY_EX\nMY_V\n---\nMY_EX\n---\nmyfn\n---\nmyal\n---\nnobody\nroot\n"],
    ["compgen -k -- fi; echo ---; compgen -A shopt -- glob; echo ---; compgen -A builtin -- comp", 0, "fi\n---\nglobasciiranges\nglobstar\n---\ncompgen\ncomplete\ncompopt\n"],
    ["compgen -W 'foo bar baz' -P '[' -S ']' -X '*a*' -- ''; echo rc:$?; compgen -W 'foo bar baz' -X '!*a*'; compgen -W 'a b' -- z; echo rc:$?", 0, "[foo]\nrc:0\nbar\nbaz\nrc:1\n"],
    ["V='one two'; compgen -W '$V three'; echo ---; compgen -W 'a{b,c}d'; echo ---; IFS=:; compgen -W 'x:y:z'", 0, "one\ntwo\nthree\n---\nab\ncd\n---\nx\ny\nz\n"],
    ["compgen -W '$(echo gen1 gen2)'; echo ---; IFS=:; compgen -W '$(echo p:q)'; echo ---; compgen -W '\"$(echo a b)\"'", 0, "gen1\ngen2\n---\np\nq\n---\na b\n"],
    ["compgen -W 'pre$(echo 1 2)post' -- p; echo ---; compgen -W '$(true)' -- x; echo rc:$?", 0, "pre1\n---\nrc:1\n"],
    ["COMP_CWORD=9; f() { echo \"$1:$2:$3:$COMP_CWORD\" > /w/fc; COMPREPLY=(zeta alpha); }; compgen -F f -- pre; echo rc:$?; cat /w/fc; echo r:$COMP_CWORD", 0, "zeta\nalpha\nrc:0\ncompgen:pre::-1\nr:9\n", { files }],
    ["f() { COMPREPLY=(a b); return 7; }; g() { compgen -F f; echo g:$?; return 9; }; g; echo $?", 0, "a\nb\ng:0\n9\n"],
    ["k() { compopt -o nospace; echo rc:$?; }; compgen -F k -- x; echo rc:$?", 0, "rc:1\nrc:1\n"],
    ["compgen -F missing -- x; echo rc:$?; compgen -C 'echo c1; echo c2' -- c; echo rc:$?", 0, "rc:1\nc1\nc2\nrc:0\n"],
    ["compgen -C 'X=in; echo $X'; echo out:$X; compgen -C 'cd /w/sub; pwd'; pwd", 0, "in\nout:in\n/w/sub\n/w/sub\n", { files }],
    ["compgen -C 'for do done' -- ''; echo rc:$?; compgen -C '' -- x; echo rc:$?", 0, "rc:2\nrc:1\n"],
    ["f() { COMPREPLY=(fromf); }; compgen -W 'fromw' -F f -C 'echo fromc'", 0, "fromw\nfromf\nfromc\n"],
    ["f() { COMPREPLY=(x); }; compgen -F f > /w/o; cat /w/o", 0, "x\n", { files }],
    ["g() { COMPREPLY=(inner); }; f() { y=$(compgen -F g); COMPREPLY=($y outer); }; compgen -F f", 0, "inner\nouter\n"],
    ["X=outer; compgen -C 'echo out; echo err >&2; exit 3' -- ''; echo after:$?", 3, "out\n"],
    ["compgen -C 'exit 5' | cat; echo after:$?", 0, "after:0\n"],
    ["compgen -C 'echo a | cat'; compgen -W '$(foo; echo after)'", 0, "a\nafter\n"],
    ["compgen -o; echo rc:$?; compgen -A nope; echo rc:$?; compgen -o nope; echo rc:$?", 0, "rc:2\nrc:2\nrc:2\n"],
    ["x=1; f() { echo in-f; }; g() { echo in-g; }; compgen -C 'f' -- ''; compgen -C 'g' -- ''", 0, "in-f\nin-g\n"],
    ["f() { echo outer; }; compgen -C 'f() { echo inner; }; f'; f", 0, "inner\ninner\n"],
    ["compgen -C 'newf() { echo n; }; newf'; newf", 0, "n\nn\n"],
    ["f() { echo hi; COMPREPLY=(x); }; compgen -C 'compgen -A function -- f'; compgen -C 'compgen -F f'; compgen -C 'f | cat'; compgen -C '(f)'", 0, "f\nhi\nx\nhi\nhi\n"],
    ["g() { echo G; }; f() { echo F; compgen -C 'g'; }; compgen -C 'f'", 0, "F\nG\n"],
    ["f() { echo hi; }; compgen -C 'f; exit 3'; echo after:$?", 3, "hi\n"],
    ["f() { echo wf; }; compgen -W '$(f)'; v='$(eval echo x)'; compgen -W '$v' -- ''", 0, "wf\n$(eval\necho\nx)\n"],
    ["f() { echo F; }; echo pre; compgen -C 'unset -f f'; echo after; f", 127, "pre\nafter\n"],
    ["f() { echo F; }; compgen -C 'unset -f f; f'; echo rc:$?; f", 127, undefined],
    ["f() { echo F; }; compgen -C 'unset -f f; f() { echo F2; }'; f", 0, "F2\n"],
    ["f() { echo F; }; compgen -C 'f() { echo F2; }; unset -f f'; f", 127, ""],
    ["f() { echo F; }; (compgen -C 'unset -f f'; f); f", 0, "F\n"],
    ["f() { echo F; }; unset f; f", 127, ""],
    ["echo pre; compgen -W '$(echo case)'; compgen -W 'a$(echo xcasey)b'; compgen -W '$(case=1; echo $case)'", 0, "pre\ncase\naxcaseyb\n1\n"],
    ["echo pre; compgen -C 'compgen -W \"a\"'; compgen -W \"a b\" -- \"a\"", 0, "pre\na\na\n"],
    ["f() { echo F; }; compgen -C 'compgen -C \"f\"'; compgen -C 'compgen -A function -- \"\"'", 0, "F\nf\n"],
  ]) compare(s, st, out, opts);
  if (!candidate) return;
  for (const s of [
    "echo pre; compgen -C 'eval echo x'", "echo pre; compgen -W '$(eval echo x)'", "echo pre; x=echo; compgen -C \"$x\"",
    "w='$(eval echo x)'; echo PRE; compgen -W \"$w\" -- ''", "w='$(eval echo x)'; echo PRE; compgen -W $w -- ''",
    "echo pre; compgen -W 'p$(\\eval echo x)s'", "echo pre; compgen -W 'a $(echo \")\") $(eval x)'", "echo pre; compgen -W 'a`eval echo x`b'",
    "echo pre; compgen -W 'a' -- \"$opt\"", "opt=-W; echo pre; compgen \"$opt\" 'a'", "f=myfn; echo pre; compgen -F \"$f\"",
    "echo pre; compgen -C '\\eval echo x'", "echo pre; compgen -C 'e\"\"val echo x'", "echo pre; compgen -C 'x=eval; $x echo hi'",
    "echo pre; compgen -C 'echo x > $f'", "cd /w; echo pre; compgen -C 'echo x > rel'", "w='$(eval x)'; echo pre; complete -W \"$w\" c",
    "c='echo x'; echo pre; complete -C \"$c\" c", "f=fn; echo pre; complete -F \"$f\" c", "opt=-W; echo pre; complete \"$opt\" x c",
    "echo pre; compgen -W '$(case x in x) echo ok;; esac)'", "echo pre; compgen -C 'compgen -W \"$x\"'",
  ]) for (const fuel of fuels) {
    const r = exec(candidate, s, fuel);
    assert.deepEqual([r.exit, r.out, r.err, r.calls, r.dirty], [2, "", "sh2: unsupported\n", [], 0], s);
  }
});
test("S7c coverage IDs and order match shipped across completion and history", () => {
  if (!candidate) return;
  for (const s of [
    "BASH_HISTORY='[\"a\"]'; history; command history; builtin history",
    "complete -W x c; complete -p c; compopt -o nospace c; complete -r c",
    "compgen -W 'a b'; compgen -W '$(echo g1 g2)'",
    "myfn() { :; }; compgen -A function -- my; compgen -A builtin -- hi",
  ]) assert.deepEqual(exec(candidate, s, 4096n, { coverage: true }).cov, exec(shipped, s, 4096n, { coverage: true }).cov, s);
  // Pre-existing S4b-3 bc2 diff: function bodies do not emit bash:cmd:Group (8).
  const fc = "f() { echo hi; }; compgen -F f; compgen -C 'echo y'";
  assert.deepEqual(exec(candidate, fc, 4096n, { coverage: true }).cov, exec(shipped, fc, 4096n, { coverage: true }).cov.filter(x => x !== 8));
});
test("S7c long completion and history runs complete beyond 255 ticks across fuels", () => {
  const hist = JSON.stringify(Array.from({ length: 120 }, (_, i) => `cmd-${i}`));
  const words = Array.from({ length: 120 }, (_, i) => `w${i}`).join(" ");
  compare(`BASH_HISTORY='${hist}'; history 3`, 0, "  118  cmd-117\n  119  cmd-118\n  120  cmd-119\n");
  compare(`compgen -W '${words}' -- w11`, 0, "w11\nw110\nw111\nw112\nw113\nw114\nw115\nw116\nw117\nw118\nw119\n");
});
