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
  let engine; const hooks = internal({ onEngine: e => { engine = e; } });
  hooks.kernel.module = mod; new Bash({ [INTERNAL]: hooks });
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
  const calls = [], cov = []; let step = fiber.run(fuel);
  for (let i = 0; i < 40000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") { if (opts.coverage) cov.push(...fiber.takeCoverage(4096)); step = fiber.run(fuel); continue; }
    assert.equal(step.tag, "host-call"); calls.push(step.val.req.tag); assert.equal(step.val.req.tag, "custom-command");
    step = fiber.resume(step.val.epoch, { tag: "command-exit", val: 0 });
  }
  assert.equal(step.tag, "done"); if (opts.coverage) cov.push(...fiber.takeCoverage(4096));
  const r = {
    exit: step.val.exitCode, status: step.val.status, calls, dirty: vfs.takeDirty().length,
    env: step.val.env.map(v => `${dec(v.name)}=${dec(v.value)}`),
    out: dec(fiber.takeStdout(65536)), err: dec(fiber.takeStderr(65536)), ...(opts.coverage ? { cov } : {}),
  };
  fiber[Symbol.dispose]?.(); vfs[Symbol.dispose]?.(); return r;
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

test("S7c history, complete, compopt, compgen and B1-B5 match across fuels", () => {
  const files = { "/w/a.txt": "A", "/w/b.txt": "B", "/w/sub/k": "" };
  const hist = JSON.stringify(Array.from({ length: 120 }, (_, i) => `cmd-${i}`));
  const words = Array.from({ length: 120 }, (_, i) => `w${i}`).join(" ");
  for (const [s, st, out, opts] of [
    ["history; echo rc:$?", 0, "rc:0\n"], ["history; echo rc:$?", 0, "rc:127\n", { commands: ["echo"] }],
    ["BASH_HISTORY='[\"one\",\"two\",\"three\"]'; history; history 2; history 0; history -c; echo \"[$BASH_HISTORY]\"; history", 0, "    1  one\n    2  two\n    3  three\n    2  two\n    3  three\n[[]]\n"],
    ["BASH_HISTORY='null'; history; echo rc:$?; BASH_HISTORY='\"ab\"'; history; BASH_HISTORY='[\"\\ud83d\\ude00\"]'; history", 0, "rc:1\n    1  a\n    2  b\n    1  😀\n"],
    ["BASH_HISTORY='[\"x\"]'; command history; builtin history --help >/dev/null; history -- -c; history -awrnpdsc 1", 0, "    1  x\n    1  x\n    1  x\n"],
    ["complete -W 'a b' -o nospace -A file -A dir -F fn cmd1; complete -p cmd1; compopt -o bashdefault +o nospace -o nospace +o plusdirs cmd1; complete -p cmd1; complete -r cmd1; complete -p cmd1; echo rc:$?", 0, "complete -o nospace -A file -A dir -W 'a b' -F fn cmd1\ncomplete -o bashdefault -o nospace -A file -A dir -W 'a b' -F fn cmd1\nrc:1\n"],
    ["complete -D -W def; complete -p; (complete -D -W sub; complete -p); complete -p; complete -r; complete -W x -- -p; complete -p -- -p", 0, "complete -W def -D\ncomplete -W sub -D\ncomplete -W def -D\ncomplete -W x -- -p\n"],
    ["complete -W x -p; complete -F; echo rc:$?; complete -o bogus x; echo rc:$?; compopt; echo rc:$?; compopt -o; echo rc:$?; compopt -o bad x; echo rc:$?", 0, "rc:2\nrc:2\nrc:1\nrc:2\nrc:2\n"],
    ["complete -W outer out; (complete -W inner in; complete -p in); complete -p in; echo rc:$?; complete -W pipe p1 | cat; complete -p p1; x=$(complete -W sub s1; complete -p s1); echo \"[$x]\"; complete -p s1; complete -p out", 0, "complete -W inner in\nrc:1\ncomplete -W pipe p1\n[complete -W sub s1]\ncomplete -W sub s1\ncomplete -W outer out\n"],
    ["cd /w; compgen -f -- a; compgen -d; compgen -o dirnames -o default -- b", 0, "a.txt\nsub\nb.txt\n", { files }],
    ["MY_V=1; export MY_EX=2; myfn() { :; }; BASH_ALIAS_myal=x; compgen -A variable -- MY_; compgen -A export -- MY_; compgen -A function -- my; compgen -A alias -- my; compgen -A user; compgen -k -- fi; compgen -A shopt -- glob; compgen -A builtin -- comp", 0, "MY_EX\nMY_V\nMY_EX\nmyfn\nmyal\nnobody\nroot\nfi\nglobasciiranges\nglobstar\ncompgen\ncomplete\ncompopt\n"],
    ["compgen -W 'foo bar baz' -P '[' -S ']' -X '*a*' -- ''; echo rc:$?; compgen -W 'foo bar baz' -X '!*a*'; compgen -W 'a b' -- z; echo rc:$?; V='one two'; compgen -W '$V three'; compgen -W 'a{b,c}d'; (IFS=:; compgen -W 'x:y:z')", 0, "[foo]\nrc:0\nbar\nbaz\nrc:1\none\ntwo\nthree\nab\ncd\nx\ny\nz\n"],
    ["compgen -W '$(echo gen1 gen2)'; (IFS=:; compgen -W '$(echo p:q)'); compgen -W '\"$(echo a b)\"'; compgen -W 'pre$(echo 1 2)post' -- p; compgen -W '$(true)' -- x; echo rc:$?", 0, "gen1\ngen2\np\nq\na b\npre1\nrc:1\n"],
    ["COMP_CWORD=9; f() { echo \"$1:$2:$3:$COMP_CWORD\" > /w/fc; COMPREPLY=(zeta alpha); return 7; }; compgen -F f -- pre; echo rc:$?; cat /w/fc; echo r:$COMP_CWORD; k() { compopt -o nospace; echo k:$?; }; compgen -F k -- x; echo rc:$?", 0, "zeta\nalpha\nrc:0\ncompgen:pre::-1\nr:9\nk:1\nrc:1\n", { files }],
    ["compgen -F missing -- x; echo rc:$?; compgen -C 'echo c1; echo c2' -- c; compgen -C 'X=in; echo $X'; echo out:$X; compgen -C 'cd /w/sub; pwd'; pwd; compgen -C 'for do done' -- ''; echo rc:$?; compgen -C '' -- x; echo rc:$?", 0, "rc:1\nc1\nc2\nin\nout:in\n/w/sub\n/w/sub\nrc:2\nrc:1\n", { files }],
    ["f() { COMPREPLY=(fromf); }; compgen -W 'fromw' -F f -C 'echo fromc'; compgen -F f > /w/o; cat /w/o; g() { COMPREPLY=(inner); }; h() { y=$(compgen -F g); COMPREPLY=($y outer); }; compgen -F h", 0, "fromw\nfromf\nfromc\nfromf\ninner\nouter\n", { files }],
    ["compgen -C 'echo out; echo err >&2; exit 3' -- ''; echo after:$?", 3, "out\n"], ["compgen -C 'exit 5' | cat; echo after:$?", 0, "after:0\n"],
    ["compgen -C 'echo a | cat'; compgen -W '$(foo; echo after)'; compgen -o; echo rc:$?; compgen -A nope; echo rc:$?; compgen -o nope; echo rc:$?", 0, "a\nafter\nrc:2\nrc:2\nrc:2\n"],
    ["f() { echo in-f; }; g() { echo in-g; }; compgen -C 'f'; compgen -C 'g'; compgen -C 'f() { echo inner; }; f'; f; compgen -C 'newf() { echo n; }; newf'; newf", 0, "in-f\nin-g\ninner\ninner\nn\nn\n"],
    ["f() { echo hi; COMPREPLY=(x); }; g() { echo G; }; compgen -C 'compgen -A function -- f'; compgen -C 'compgen -F f'; compgen -C 'f | cat'; compgen -C '(f)'; compgen -C 'g'; compgen -C 'compgen -C \"f\"'; compgen -C 'compgen -A function -- \"\"'", 0, "f\nhi\nx\nhi\nhi\nG\nhi\nf\ng\n"],
    ["f() { echo hi; }; compgen -C 'f; exit 3'; echo after:$?", 3, "hi\n"], ["f() { echo F; }; echo pre; compgen -C 'unset -f f'; echo after; f", 127, "pre\nafter\n"],
    ["f() { echo F; }; compgen -C 'unset -f f; f'; echo rc:$?; f", 127, undefined], ["f() { echo F; }; compgen -C 'unset -f f; f() { echo F2; }'; f", 0, "F2\n"],
    ["f() { echo F; }; compgen -C 'f() { echo F2; }; unset -f f'; f", 127, ""], ["f() { echo F; }; (compgen -C 'unset -f f'; f); f", 0, "F\n"], ["f() { echo F; }; unset f; f", 127, ""],
    ["f() { echo wf; }; compgen -W '$(f)'; v='$(eval echo x)'; compgen -W '$v' -- ''; echo pre; compgen -W '$(echo case)'; compgen -W 'a$(echo xcasey)b'; compgen -W '$(case=1; echo $case)'; compgen -C 'compgen -W \"a\"'; compgen -W \"a b\" -- \"a\"", 0, "wf\n$(eval\necho\nx)\npre\ncase\naxcaseyb\n1\na\na\n"],
    [`BASH_HISTORY='${hist}'; history 3`, 0, "  118  cmd-117\n  119  cmd-118\n  120  cmd-119\n"], [`compgen -W '${words}' -- w11`, 0, "w11\nw110\nw111\nw112\nw113\nw114\nw115\nw116\nw117\nw118\nw119\n"],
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
  for (const s of [
    "BASH_HISTORY='[\"a\"]'; history; command history; builtin history", "complete -W x c; complete -p c; compopt -o nospace c; complete -r c",
    "compgen -W 'a b'; compgen -W '$(echo g1 g2)'", "myfn() { :; }; compgen -A function -- my; compgen -A builtin -- hi", "f() { echo hi; }; compgen -F f; compgen -C 'echo y'",
  ]) assert.deepEqual(exec(candidate, s, 4096n, { coverage: true }).cov, exec(shipped, s, 4096n, { coverage: true }).cov, s);
});
