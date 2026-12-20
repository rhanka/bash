import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = (path) => new WebAssembly.Module(readFileSync(path));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];

function exec(mod, script, fuel, { rawScript = false } = {}) {
  let engine;
  const hooks = internal({ onEngine: (e) => { engine = e; } });
  hooks.kernel.module = mod;
  new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1000000n);
  const shell = engine.Shell.create(vfs, {
    limits: { profile: "contain", overrides: [] },
    grants: { customCommands: true, hostFs: true },
    customCommands: ["foo"], env: [], defaultLayout: false, trace: false, coverage: false,
  });
  const src = typeof script === "string" ? enc(script) : script;
  const fiber = engine.Fiber.spawn(shell, undefined, { script: src, args: [], env: [], replaceEnv: false, rawScript });
  let calls = 0, step = fiber.run(fuel);
  for (let i = 0; i < 200000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") { step = fiber.run(fuel); continue; }
    calls++; step = fiber.resume(step.val.epoch, { tag: "command-exit", val: 0 });
  }
  assert.equal(step.tag, "done", "fiber did not complete");
  const out = {
    exit: step.val.exitCode, status: step.val.status,
    stdout: Buffer.from(fiber.takeStdout(65536)).toString("latin1"),
    stderr: dec(fiber.takeStderr(65536)), calls, dirty: vfs.takeDirty().length,
  };
  fiber[Symbol.dispose]?.(); vfs[Symbol.dispose]?.();
  return out;
}

const CASES = [
  ["hd-noend", "cat <<EOF\nno end"], ["hd-noend-nl", "cat <<EOF\nno end\n"],
  ["hd-empty", "cat <<EOF"], ["hd-empty-nl", "cat <<EOF\n"],
  ["hd-dash-noend", "cat <<-EOF\n\tbody"], ["hd-dash-onlytab", "cat <<-EOF\n\t"],
  ["hd-dash-prefix", "cat <<-EOF\n\tEO"], ["hd-dash-closed-eof", "cat <<-EOF\n\tEOF"],
  ["hd-unstripped-tab", "cat <<EOF\n\tEOF"], ["hd-quoted-noend", "cat <<'EOF'\n$x"],
  ["hd-dquoted-noend", "cat <<\"EOF\"\n$x"], ["hd-expand-noend", "x=hi; cat <<EOF\n$x"],
  ["hd-two-second-noend", "cat <<A\n1\nA\ncat <<B\n2"], ["hd-two-both-noend", "cat <<A <<B\n1\n2"],
  ["hd-in-sub-noend", "x=$(cat <<EOF\nbody"], ["hd-after-effects", "echo before; touch /f; foo; cat <<EOF\nno end"],
  ["eof-sq", "echo 'abc"], ["eof-dq", "echo \"abc"],
  ["eof-paren", "echo $(foo"], ["eof-paren-nl", "echo $(foo\nbar"],
  ["eof-dq-paren", "echo \"$(foo"], ["eof-paren-dq", "echo $(echo \"foo"],
  ["eof-paren-sq", "echo $(echo 'foo"], ["eof-paren-brace", "echo $(echo ${x"],
  ["eof-brace", "echo ${x"], ["eof-dq-brace", "echo \"${x"],
  ["eof-brace-paren", "echo ${x:-$(foo"], ["eof-arith", "echo $((1+"],
  ["eof-2paren", "echo $((1+$(2)"], ["eof-paren-cmt", "echo $(echo # cmt"],
  ["eof-emoji-col", "echo 😀$(x"], ["eof-latin1-col", Buffer.from("echo \xc3\xa9$(x", "latin1"), true],
  ["tok-rbrace", "echo a; }"], ["tok-rparen", "echo a )"],
  ["tok-rbrace-only", "}"], ["tok-rparen-only", ")"],
  ["tok-rbrace-in-if", "if true; then echo a; }\nfi"], ["tok-for-fi", "for x in a; do echo $x; fi"],
  ["tok-group-fi", "{ echo a; fi"], ["tok-sub-rbrace", "( echo a; }"],
  ["tok-if-empty-semi", "if ; then echo a; fi"], ["tok-while-empty-semi", "while ; do echo a; done"],
  ["tok-elif-empty-semi", "if true; then echo a; elif ; then echo b; fi"], ["tok-arr-eof", "a=(1 2"],
  ["tok-esac-root", "echo a; esac"], ["tok-lp-after-cmd", "echo a (x)"],
  ["tok-else-else", "if true; then echo a; else echo b; else echo c; fi"], ["tok-redir-eof", "echo a >"],
  ["tok-hd-delim-eof", "cat <<"], ["tok-root-rbrace-pipe", "echo a; } | cat"],
  ["tok-root-then-if", "echo before; touch /f; foo; }\nif"], ["case-esac-rp", "case esac in esac) echo e;; esac"],
  ["nul-unq", "echo a\0b"], ["nul-dq", "echo \"a\0b\""], ["nul-sq", "echo 'a\0b'"],
  ["nul-asg", "x=a\0b; echo \"$x\""], ["nul-hd", "cat <<EOF\na\0b\nEOF"], ["nul-cmt", "# c\0\necho hi"],
  ["nul-dollar-paren", "echo $\0(x)"], ["nul-dollar-brace", "echo $\0{x}"],
  ["brace-lit", "echo {a}"], ["brace-lit-nested", "echo a{b}c"],
  ["raw-ff", Buffer.from("echo a\xffb", "latin1"), true],
  ["raw-surr", Buffer.from([0x65, 0x63, 0x68, 0x6f, 0x20, 0xed, 0xa0, 0x80]), true],
  ["raw-overlong", Buffer.from([0x65, 0x63, 0x68, 0x6f, 0x20, 0xc0, 0xaf]), true],
  ["raw-trunc2", Buffer.from([0x65, 0x63, 0x68, 0x6f, 0x20, 0xc3]), true],
  ["raw-cont", Buffer.from([0x65, 0x63, 0x68, 0x6f, 0x20, 0x80]), true],
  ["raw-hd-ff", Buffer.from("cat <<EOF\n\xff\nEOF", "latin1"), true],
  ["arg-arr-syntax", "cat a=(1) | cat"],
  ["lineno-pexp-nl", "echo a\necho ${LINENO:-d}"],
  ["lineno-pexp-sub", "echo a\necho b\nv=$(echo ${LINENO:-0})\necho \"${LINENO:-0}:$v\""],
  ["lineno-pexp-digits", "echo a\necho b\necho c\necho d\necho e\necho f\necho g\necho h\necho i\necho ${#LINENO}"],
  ["lineno-pexp-cond", "echo a\n[[ ${LINENO:-0} == 2 ]] && echo ok || echo bad"],
  ["lineno-pexp-loop", "for i in 1 2; do\necho ${LINENO:-0}\ndone"],
  ["late-brace-eof", "echo before; touch /f; foo; echo ${x"],
  ["late-paren-eof", "echo before; touch /f; foo; echo $(x"],
  ["late-arr-eof", "echo before; touch /f; foo; a=(1 2"],
  ["late-syntax-then-quote", "echo a; }\necho 'unterminated"],
  ["op-case-in-if", "if ;; do\na"], ["op-case-in-while", "while ;; do\na"],
];

test("SZ-BC2 S4c diagnostics, here-doc EOF, NUL/surrogates and LINENO match across fuels", () => {
  for (const [name, script, rawScript = false] of CASES) {
    const base = exec(shipped, script, fuels.at(-1), { rawScript });
    for (const fuel of fuels) {
      assert.deepEqual(exec(shipped, script, fuel, { rawScript }), base, `shipped fuel ${fuel}: ${name}`);
      if (!candidate) continue;
      const cur = exec(candidate, script, fuel, { rawScript });
      if (cur.stderr === "sh2: unsupported\n") {
        assert.deepEqual([cur.exit, cur.stdout, cur.calls, cur.dirty], [2, "", 0, 0], `dirty unsup: ${name}`);
      } else {
        assert.deepEqual(cur, base, `cand fuel ${fuel}: ${name}`);
      }
    }
  }
});

test("SZ-BC2 S4c pre-effect rejections leave no writes or host calls", () => {
  if (!candidate) return;
  for (const [name, script, wantErr] of [
    ["late-root-rbrace", "echo before; touch /f; foo; }", "bash: syntax error: Parse error at 1:1: syntax error near unexpected token `}'\n"],
    ["late-root-rparen", "echo before; touch /f; foo; )", "bash: syntax error: Parse error at 1:1: syntax error near unexpected token `)'\n"],
  ]) {
    for (const fuel of fuels) {
      const cur = exec(candidate, script, fuel);
      assert.deepEqual([cur.exit, cur.stdout, cur.stderr, cur.calls, cur.dirty], [2, "", wantErr, 0, 0], `${name} fuel ${fuel}`);
    }
  }
  // S5b (merged from main) admits brace expansion: these now match the shipped engine.
  for (const script of ["echo before; touch /f; foo; echo {a,b}", "echo before; touch /f; foo; echo {{a,b}}"]) {
    const base = exec(shipped, script, fuels.at(-1));
    for (const fuel of fuels) {
      assert.deepEqual(exec(shipped, script, fuel), base, `shipped fuel ${fuel}: ${script}`);
      assert.deepEqual(exec(candidate, script, fuel), base, `cand fuel ${fuel}: ${script}`);
    }
  }
  for (const script of [
    "echo before; touch /f; foo; echo $LINENO",
    "echo before; touch /f; foo; echo `unterminated",
  ]) {
    for (const fuel of fuels) {
      const cur = exec(candidate, script, fuel);
      assert.deepEqual([cur.exit, cur.stdout, cur.stderr, cur.calls, cur.dirty], [2, "", "sh2: unsupported\n", 0, 0], `${script} fuel ${fuel}`);
    }
  }
});

test("SZ-BC2 S4c candidate matches recorded oracle snapshots across fuels", () => {
  if (!candidate) return;
  const c = JSON.parse(readFileSync(new URL("./cases/szbc2-s4c/diag.case.json", import.meta.url), "utf8"));
  const s = JSON.parse(readFileSync(new URL("./cases/szbc2-s4c/diag.snap.json", import.meta.url), "utf8"));
  for (let i = 0; i < c.steps.length; i++) {
    for (const fuel of fuels) {
      const cur = exec(candidate, c.steps[i].script, fuel);
      assert.deepEqual([cur.exit, cur.stdout, cur.stderr], [s.steps[i].exitCode, s.steps[i].stdout, s.steps[i].stderr], `oracle ${i} fuel ${fuel}`);
    }
  }
});
