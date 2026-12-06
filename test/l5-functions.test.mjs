// L5-1 behaviour on the release kernel: the §6 Group A scripts with the results spec/lots/L5.md
// states, until the Room-1 snapshots of `test/cases/l5/` replace them in the parity gate.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";

const CASES = [
  ["fn-scope-dynamic", 'x=g; f(){ local x=f; g; echo "f:$x"; }; g(){ echo "g:$x"; x=changed; }; f; echo "top:$x"', "g:f\nf:changed\ntop:g\n"],
  ["fn-local-unset-and-tempenv", 'f(){ local a; echo "[${a-unset}]"; local b=1 b=2; echo $b; }; a=outer f; f', "[outer]\n2\n[unset]\n2\n"],
  ["fn-local-flags-quirk", 'f(){ local -r r=1; r=2; echo $r; local -A m; m[k]=v; m[1]=w; echo "${m[0]-none}|${!m[*]}"; local -i n=1+1; echo $n; }; f', "2\nv|0 1\n1+1\n"],
  ["fn-declare-is-local", 'f(){ declare d=in; declare -g g=glob; typeset t=t; }; d=out; f; echo "$d|$g|${t-unset}"', "out|glob|unset\n"],
  ["fn-attrs-global-quirk", 'f(){ local -n r=x; }; f; r=5; echo "[$r][${x-unset}]"', "[][unset]\n"],
  ["fn-positional-restore", 'set -- a b c; f(){ echo "$#:$*"; set -- z; echo "$1"; }; f 1 2; echo "$#:$*"', "2:1 2\nz\n3:a b c\n"],
  ["fn-callstack-vars", 'g(){ echo "${FUNCNAME[*]}|${BASH_LINENO[0]}|${BASH_SOURCE[0]}"; }\nf(){ g; }; f; echo "[${FUNCNAME[*]}]"', "g f|2|main\n[]\n"],
  ["break-through-function", "f(){ break; }; for i in 1 2 3; do echo $i; f; done; echo done; g(){ continue; }; for i in a b; do g; echo no; done; echo end", "1\ndone\nend\n"],
  ["subshell-exit-return-break", "(exit 5; echo NO_EXIT); echo e:$?; f() ( return 3; echo NO_RET ); f; echo r:$?; for i in 1 2; do (break 0; echo NO_B0); echo b$i:$?; done; (break 0; echo out_sub_ok); echo end:$?", "e:5\nr:3\nb1:0\nb2:0\nout_sub_ok\nend:0\n"],
];

for (const [name, script, stdout] of CASES) {
  test(`l5/${name}`, async () => {
    const r = await new Bash().exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [stdout, "", 0]);
  });
}

const run = (script) => new Bash().exec(script).then((r) => [r.stdout, r.stderr, r.exitCode]);

test("l5/break-pipeline-subshell", async () => {
  const script = "for i in 1 2; do echo $i; echo | break; echo NO_AFTER_PIPE; done; for i in 1 2; do (break; echo NO_SUB_B); echo sB:$i:$?; done; for i in 1 2; do (continue; echo NO_SUB_C); echo sC:$i:$?; done; z=top; q(){ local z=in; break; echo NO_Q; }; for i in 1 2; do (q; echo NO_Q_SUB); echo sq:$i:$?:$z; done; echo end";
  assert.deepEqual(
    await run(script),
    ["1\nsB:1:0\nsB:2:0\nsC:1:0\nsC:2:0\nNO_Q_SUB\nsq:1:0:top\nNO_Q_SUB\nsq:2:0:top\nend\n", "subshell exit\nsubshell exit\n", 0],
  );
});

test("l5/fn-positional-restore-env", async () => {
  const r = await new Bash().exec('set -- a b c; f(){ echo "$#:$*"; set -- z; echo "$1"; }; f 1 2; echo "$#:$*"');
  assert.equal(r.exitCode, 0);
  assert.equal(r.env["1"], "a");
  assert.equal(r.env["2"], "b");
  assert.equal(r.env["3"], "c");
  assert.equal(r.env["#"], "3");
  assert.equal(r.env["@"], "a b c");
  assert.equal(r.env["*"], "z");
});

test("l5/fn-local-errors", async () => {
  assert.deepEqual(await run("local x=1; echo s:$?"), ["s:1\n", "bash: local: can only be used in a function\n", 0]);
  assert.deepEqual(await run("f(){ local 1x=3; echo s:$?; }; f"), ["s:1\n", "bash: local: `1x=3': not a valid identifier\n", 0]);
  assert.deepEqual(await run("readonly R=1; f(){ local R=2; echo no; }; f; echo after"), ["", "bash: R: readonly variable\n", 1]);
});

test("l5/fn-return-forms", async () => {
  const err = "bash: return: abc: numeric argument required\nbash: return: can only `return' from a function or sourced script\n";
  assert.deepEqual(await run("f(){ return 257; }; f; echo $?; g(){ false; return; }; g; echo $?; h(){ return abc; echo still; }; h; echo $?; return 3; echo top:$?"), ["1\n1\nstill\n0\ntop:1\n", err, 0]);
});

test("l5/break-args-fatal", async () => {
  const b0 = await new Bash().exec("for i in 1; do break 0; done; echo after");
  assert.deepEqual([b0.stdout, b0.stderr, b0.exitCode], ["", "bash: break: 0: numeric argument required\n", 128]);
  assert.equal(b0.env.i, undefined);
  assert.equal(b0.env["?"], undefined);
  const c0 = await new Bash().exec("for i in 1; do continue abc; done; echo after");
  assert.deepEqual([c0.stdout, c0.stderr, c0.exitCode], ["", "bash: continue: abc: numeric argument required\n", 1]);
  assert.equal(c0.env.i, undefined);
  assert.equal(c0.env["?"], undefined);
  const b2 = await new Bash().exec("for i in 1; do break 1 2; done; echo after");
  assert.deepEqual([b2.stdout, b2.stderr, b2.exitCode], ["", "bash: break: too many arguments\n", 1]);
  assert.equal(b2.env.i, undefined);
  assert.equal(b2.env["?"], undefined);
  assert.deepEqual(
    await run(
      "x=top; f(){ local x=fn; break 0; echo NO_FN; }; (for i in 1; do f; echo NO_LOOP; done; echo NO_SUB); echo sub_b:$?:$x; " +
      "g(){ local x=fn; continue abc; echo NO_G; }; (for i in 1; do g; echo NO_LOOP2; done; echo NO_SUB2); echo sub_c:$?:$x; " +
      "h(){ local x=fn; break 1 2; echo NO_H; }; (for i in 1; do h; done; echo NO_SUB3); echo sub_m:$?:$x",
    ),
    [
      "sub_b:128:top\nsub_c:1:top\nsub_m:1:top\n",
      "bash: break: 0: numeric argument required\nbash: continue: abc: numeric argument required\nbash: break: too many arguments\n",
      0,
    ],
  );
  assert.deepEqual(
    await run(
      "x=top; f(){ local x=fn; break 0; echo NO_FN; }; for i in 1 2; do echo a | { f; echo NO_STAGE; }; echo pipe:$i:$?:$x; done; " +
      "y=$(for j in 1; do f; echo NO_SUBST; done); echo subst:$?:$y:$x",
    ),
    [
      "pipe:1:128:top\npipe:2:128:top\nsubst:128::top\n",
      "bash: break: 0: numeric argument required\nbash: break: 0: numeric argument required\nbash: break: 0: numeric argument required\n",
      0,
    ],
  );
  assert.deepEqual(
    await run(
      "for i in 1 2; do break +1; echo NO_PLUS; done; echo plus:$?; " +
      "for i in 1 2; do echo pre:$i; continue +1; echo NO_CPLUS; done; echo cplus:$?; " +
      "break 0; echo out0:$?; continue abc; echo outc:$?; break 1 2; echo outm:$?",
    ),
    ["plus:0\npre:1\npre:2\ncplus:0\nout0:0\noutc:0\noutm:0\n", "", 0],
  );
});

test("l5/nameref-chain-and-cycle", async () => {
  const script = "a=1; declare -n r=a s=r; s=2; echo \"$a\"; arr=(x y z); declare -n e='arr[1]'; e=Y; echo \"${arr[*]}\"; declare -n c1=c2 c2=c1; echo \"[$c1]\"; c1=v; echo s:$?; declare -n bad=@; echo b:$?";
  const err = "bash: c1: circular name reference\nbash: declare: `@': invalid variable name for name reference\n";
  assert.deepEqual(await run(script), ["2\nx Y z\n[]\ns:1\nb:1\n", err, 0]);
});

test("l5/fn-call-depth-cap", async () => {
  const r = await new Bash({ executionLimits: { maxCallDepth: 20 } }).exec("f(){ echo -n .; f; }; f; echo unreachable");
  assert.deepEqual([r.stdout, r.exitCode], [".".repeat(20), 126]);
});

test("l5/fatal-exit-env-unwind", async () => {
  const r1 = await new Bash().exec("g=global; f(){ local x=1; ( g=sub; local g=2; for i in 1; do break 0; done ); }; f");
  assert.equal(r1.exitCode, 128);
  assert.equal(r1.env.g, "global");
  assert.equal(r1.env.x, undefined);

  const r2 = await new Bash().exec("( for i in 1; do g=sub; break 0; done )");
  assert.equal(r2.exitCode, 128);
  assert.equal(r2.env.g, undefined);

  const r3 = await new Bash().exec("g=global; f(){ for i in 1; do break 0; done; }; g=tmp f");
  assert.equal(r3.exitCode, 128);
  assert.equal(r3.env.g, undefined);
  assert.equal(r3.env["?"], undefined);

  const r4 = await new Bash().exec("f(){ for i in 1; do break 0; done; }; g=tmp f");
  assert.equal(r4.exitCode, 128);
  assert.equal(r4.env.g, undefined);
  assert.equal(r4.env["?"], undefined);
});

test("l5/local-redir-nameref-append-and-large-break", async () => {
  assert.deepEqual(
    await run('f(){ local a; echo "[${a-unset}]"; }; a=outer f >/out; cat /out; echo "[${a-unset}]"'),
    ["[outer]\n[unset]\n", "", 0],
  );
  assert.deepEqual(await run("declare -n r=t; t=a; r+=b; echo $t"), ["ab\n", "", 0]);
  assert.deepEqual(
    await run("for i in 1 2; do for j in 1 2; do echo $i$j; break 9223372036854775808; done; echo outer$i; done"),
    ["11\n", "", 0],
  );
});
