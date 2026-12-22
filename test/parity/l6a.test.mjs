// L6a-1 parity replay (declare/typeset, local) + direct Group D assertions (V32, V34-V38 narrowed, V129-V132).
// readonly/export L6a semantics move to the L6a-1b follow-up patch (tmp/readonly-export-followup.patch);
// the declare -g hidden-global update (V31) and declaration caps (V33) move to tmp/declare-g-caps-followup.patch.
import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/l6a"),
  snapshotsDir: path("../cases/l6a"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l6a.json"),
});

test("l6a/44-div-nameref-readonly-and-cycles (V32): readonly referent fatal via declare, cycle recoverable", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "(readonly R=keep; declare -n nr=R; declare nr=hack; echo no); echo d:$?; dest=old; declare -n nr=dest; declare nr=new; echo \"dest=$dest\"; declare -n c1=c2 c2=c1; declare c1=x; echo cyc:$?",
  );
  assert.deepEqual(
    [r.stdout, r.stderr, r.exitCode],
    ["d:1\ndest=new\ncyc:1\n", "bash: R: readonly variable\nbash: c1: circular name reference\n", 0],
  );
});

test("l6a/04b-declare-f-listings (V35 retired): -f lists bodies, -F names, operands check existence", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "alpha(){ echo a; }; beta(){ :; }; declare -f; echo ---; declare -F; echo ---; declare -f alpha; echo a:$?; declare -f alpha missing; echo m:$?; declare -F alpha missing; echo n:$?",
  );
  assert.deepEqual(
    [r.stdout, r.stderr, r.exitCode],
    ["alpha ()\n{\n    # function body\n}\nbeta ()\n{\n    # function body\n}\n---\ndeclare -f alpha\ndeclare -f beta\n---\na:0\nm:1\nalpha\nn:1\n", "", 0],
  );
});

test("l6a/05b-assoc-decl-subscript (V36): associative declaration subscripts keep the raw key", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "declare -A m=(); declare m[kk]=vv; echo \"kk:${m[kk]}|${m[0]-none}\"; declare m[kk]+=tail; echo \"app:${m[kk]}\"; declare -A n[kk]=nv; echo \"n:${n[kk]}\"; declare -a a=(); declare a[1+2]=iv; echo \"idx:${a[3]}\"; declare -ia ia=(1); declare ia[0]+=2; echo \"isum:${ia[0]}\"",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["kk:vv|none\napp:vvtail\nn:nv\nidx:iv\nisum:3\n", "", 0]);
});

test("l6a/02-declare-print-arrays-filters (V37 narrowed): declare -p formats, bare -a/-A list arrays", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "declare -a pi=([0]=a [5]='b c'); echo \"pi:${pi[0]}|${pi[5]}\"; declare -p pi; echo \"p:$?\"; declare -a; echo \"a:$?\"; declare -A; echo \"A:$?\"",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["pi:a|b c\ndeclare -a pi=([0]=\"a\" [5]=\"b c\")\np:0\ndeclare -a PIPESTATUS=([0]=\"0\")\ndeclare -a pi=([0]=\"a\" [5]=\"b c\")\na:0\nA:0\n", "", 0]);
});

test("l6a/01-declare-print-scalars (V38 narrowed): bare declare lists scalars", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec("s1=x; declare > /f; grep -c '^s1=x$' /f; echo \"d:$?|$s1\"");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["1\nd:0|x\n", "", 0]);
});

test("declare listings in the default shell (B5, V38 narrowed, V41 printed form)", async () => {
  assert.deepEqual(await run("declare -p BASHOPTS SHELLOPTS; echo s:$?"), [
    "declare -r BASHOPTS=\"globskipdots\"\ndeclare -r SHELLOPTS=\"braceexpand:hashall:interactive-comments\"\ns:0\n", "", 0,
  ]);
  assert.deepEqual(await run("readonly r1=plain; readonly"), [
    "declare -r BASHOPTS=\"globskipdots\"\ndeclare -r SHELLOPTS=\"braceexpand:hashall:interactive-comments\"\ndeclare -r r1=\"plain\"\n", "", 0,
  ]);
  assert.deepEqual(await run("export x=1; export -n x; export -p; declare -p x; echo \"v:$x\""), [
    "declare -x HOME=\"/home/user\"\ndeclare -x OLDPWD=\"/home/user\"\ndeclare -x PATH=\"/usr/bin:/bin\"\ndeclare -x PWD=\"/home/user\"\ndeclare -- x=\"1\"\nv:1\n", "", 0,
  ]);
  assert.deepEqual(await run("declare u1; f(){ local lu; declare -p u1 lu; }; f"), ["declare -- u1\ndeclare -- lu\n", "", 0]);
});

test("l6a/52-div-subscript-above-max-safe-int (V34): oversized declaration subscript rejected", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "a=(x); declare a[9007199254740991]=edge; echo \"max:$?:${#a[@]}\"; declare a[9007199254740992]=over; echo \"over:$?:${#a[@]}:${a[9007199254740991]}\"; typeset a[9223372036854775807]=imax ok=1; echo \"imax:$?:${#a[@]}:$ok\"",
  );
  assert.deepEqual(
    [r.stdout, r.stderr, r.exitCode],
    [
      "max:0:2\nover:1:2:edge\nimax:1:2:1\n",
      "bash: line 1: a[9007199254740992]: bad array subscript\nbash: line 1: a[9223372036854775807]: bad array subscript\n",
      0,
    ],
  );
});

const run = (script) => new Bash({ executionLimitProfile: "normal" }).exec(script).then((r) => [r.stdout, r.stderr, r.exitCode]);

test("l6a/13-unset-scoping-cells-tempenv (V37 narrowed): scoping steps strict", async () => {
  assert.deepEqual(await run('x=global; f(){ local x=loc; unset x; echo "in:[${x-u}]"; }; f; echo "out:$x"'), ["in:[u]\nout:global\n", "", 0]);
  assert.deepEqual(await run('x=global; g(){ unset x; }; f(){ local x=loc; g; echo "in:$x"; }; f; echo "out:$x"'), ["in:global\nout:global\n", "", 0]);
  assert.deepEqual(await run('x=g; h(){ unset x; }; m(){ local x=m; h; echo "m:$x"; }; top(){ local x=t; m; echo "t:$x"; }; top'), ["m:t\nt:t\n", "", 0]);
  assert.deepEqual(await run('x=global; f(){ unset x; echo "in:$x"; }; x=temp f; echo "out:$x"'), ["in:global\nout:global\n", "", 0]);
});

test("l6a/40-div-unset-var-first (V60): variable first, function kept", async () => {
  assert.deepEqual(
    await run('both(){ echo fn_ok; }; both=val; unset both; echo "v=[${both-u}]"; both; unset -v both; both; unset both; both 2>/dev/null; echo "gone:$?"; declare decl_only; decl_only(){ echo fn2_ok; }; unset decl_only; decl_only'),
    ["v=[u]\nfn_ok\nfn_ok\ngone:127\nfn2_ok\n", "", 0],
  );
});

test("l6a/42-div-unset-nameref-flag (V61): unset -n removes the reference only", async () => {
  assert.deepEqual(
    await run('target=intact; declare -n ref=target; unset -n ref; echo "$target|[${ref-u}]"; declare -n r2=target; unset -nv r2; declare -n r3=target; unset -vn r3; echo "$target|[${r2-u}]|[${r3-u}]"'),
    ["intact|[u]\nintact|[u]|[u]\n", "", 0],
  );
  assert.deepEqual(
    await run('readonly R=keep; declare -n ref=R; unset -n ref; echo "ok:$?:$R:[${ref-u}]"; t2=keep; readonly -n ro_ref=t2; unset -n ro_ref; echo "ro:$?:$t2:$ro_ref"'),
    ["ok:0:keep:[u]\nro:1:keep:keep\n", "bash: unset: ro_ref: cannot unset: readonly variable\n", 0],
  );
  assert.deepEqual(await run('unset -vf x; echo "vf:$?"; unset -nf x; echo "nf:$?"'), [
    "vf:1\nnf:1\n",
    "bash: unset: cannot simultaneously unset a function and a variable\nbash: unset: cannot simultaneously unset a function and a variable\n",
    0,
  ]);
});

test("l6a/47-div-unset-subscript-bounds (V62): sparse negative subscript and MAX_SAFE_INT bound", async () => {
  assert.deepEqual(
    await run('a=([0]=first [10]=last); unset \'a[-2]\'; echo "keep:${!a[*]}:${a[*]}"; unset \'a[-1]\'; echo "after:${!a[*]}:${a[*]}"; unset \'a[-12]\'; echo "oob:$?"'),
    ["keep:0 10:first last\nafter:0:first\noob:1\n", "bash: line 1: unset: [-12]: bad array subscript\n", 0],
  );
  assert.deepEqual(await run("a=(x); unset 'a[9007199254740992]'; echo \"big:$?:${#a[@]}\""), [
    "big:1:1\n",
    "bash: line 1: unset: [9007199254740992]: bad array subscript\n",
    0,
  ]);
});

test("l6a/57-div-unset-cross-frame-retire (V63): writes and second unset survive the return", async () => {
  assert.deepEqual(
    await run('x=G; w(){ unset x; x=W; }; f(){ local x=L; w; echo "in:$x"; }; f; echo "out:$x"; y=G; u(){ unset y; unset y; }; h(){ local y=L; u; echo "in:[${y-u}]"; }; h; echo "out:[${y-u}]"; a=(g1 g2); wa(){ unset a; a=(w1); }; fa(){ local -a a=(l1); wa; echo "in:${a[*]}"; }; fa; echo "out:${a[*]}"'),
    ["in:W\nout:W\nin:[u]\nout:[u]\nin:w1\nout:w1\n", "", 0],
  );
  assert.deepEqual(
    await run('x=global; f(){ unset x; x=w; }; x=temp f; echo "out:$x"; y=global; g(){ unset y; unset y; }; y=temp g; echo "out:[${y-u}]"; unset z; h(){ unset z; z=w; }; z=temp h; echo "out:[${z-u}]"'),
    ["out:w\nout:[u]\nout:[w]\n", "", 0],
  );
});

test("L6a-3 case 39 replaces only the current shell scope", async () => {
  const steps = [
    ["trap 'echo EXIT_RAN' EXIT; trap 'echo ERR_RAN' ERR; exec echo replaced; echo unreachable", "replaced\n", 0],
    ["trap 'echo TOP_ERR' ERR; (trap 'echo SUB_EXIT' EXIT; trap 'echo SUB_ERR' ERR; exec false; echo no); echo parent:$?", "TOP_ERR\nparent:1\n", 0],
    ["exec echo left | cat; echo pipe:$?", "left\npipe:0\n", 0],
    ["PATH=/mybin:/usr/bin; trap 'echo NO' EXIT; FOO=temp exec -- show; echo no", "FOO=temp\n", 4],
    ["(trap 'echo FAIL_EXIT:$?' EXIT; trap 'echo NO_ERR' ERR; exec nosuch_cmd 2>/dev/null; echo no); echo rc:$?", "FAIL_EXIT:127\nrc:127\n", 0],
    ["shopt -s execfail; trap 'echo TOP_ERR:$?' ERR; trap 'echo TOP_EXIT:$?' EXIT; FOO=t exec nosuch_cmd >/f 2>/dev/null; echo \"cont:$?:[${FOO-u}]\"; cat /f; (trap 'echo SUB_FAIL:$?' EXIT; exec nosuch_cmd 2>/dev/null; echo no); echo sub:$?", "", 0],
    ["(trap 'echo E126:$?' EXIT; exec /noexec 2>/dev/null); echo a:$?; (trap 'echo E127:$?' EXIT; exec caller 2>/dev/null); echo b:$?", "E126:126\na:126\nE127:127\nb:127\n", 0],
  ];
  for (const [script, stdout, exitCode] of steps) {
    const bash = new Bash({ files: { "/mybin/show": { content: 'echo "FOO=$FOO"\nexit 4\n', mode: 493 }, "/noexec": ":" } });
    const r = await bash.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [stdout, "", exitCode], script);
    if (script.startsWith("shopt")) {
      assert.equal(await bash.fs.readFile("/f"), "TOP_ERR:127\ncont:127:[u]\n".repeat(2) + "SUB_FAIL:127\nTOP_ERR:127\nsub:127\nTOP_EXIT:0\n");
    }
  }
});

test("L6a-3 case 45 uses effective PATH and restricts builtin dispatch", async () => {
  const bash = new Bash({ files: {
    "/mybin/u.sh": { content: ":", mode: 493 },
    "/mybin/ls": { content: "echo fake", mode: 493 },
    "/usr/bin/caller": { content: "echo ESCAPE_CALLER", mode: 493 },
    "/mybin/echo": { content: "echo ESCAPE_ECHO", mode: 493 },
  } });
  const r = await bash.exec("PATH=/mybin:/usr/bin; fn(){ :; }; command -v fn u.sh; command -V fn u.sh; command -v ls; command -pv ls; command -pV ls; builtin echo safe; builtin caller; builtin echo caller:$?");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], [
    "fn\n/mybin/u.sh\nfn is a function\nu.sh is /mybin/u.sh\n/mybin/ls\n/usr/bin/ls\nls is /usr/bin/ls\nsafe\ncaller:127\n",
    "bash: caller: command not found\n", 0,
  ]);
});

test("L6a-3 case 46 isolates executable scripts from caller state", async () => {
  const content = `#!/no/such/interp
echo "L=$LINENO|EX=${"${EX-u}"}|UN=${"${UN-u}"}|10=${"${10-u}"}|-=$-"
fn 2>/dev/null; echo "fn:$?"
local z=1; echo "loc:$?"
return 7; echo "ret:$?"
break
trap 'echo CHILD_EXIT' EXIT
`;
  const bash = new Bash({ files: { "/mybin/iso": { content, mode: 493 } } });
  const r = await bash.exec("export EX=1; UN=2; set -e; fn(){ echo LEAK; }; trap 'echo PARENT_EXIT' EXIT; wrap(){ local UN=loc; for i in 1 2; do iso p1 p2 p3 p4 p5 p6 p7 p8 p9 p10; echo iter:$i:$?; done; }; PATH=/mybin:/usr/bin; wrap");
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, [1, 2].map(i => `L=2|EX=1|UN=u|10=p10|-=hBs\nfn:127\nloc:1\nret:1\nCHILD_EXIT\niter:${i}:0\n`).join("") + "PARENT_EXIT\n");
  assert.equal(r.stderr, "bash: local: can only be used in a function\nbash: return: can only `return' from a function or sourced script\n".repeat(2));
});

test("L6a-3 case 71 replaces the scope with the builtin's own failure", async () => {
  const steps = [
    ["shopt -s execfail; trap 'echo NO_EXIT' EXIT; trap 'echo NO_ERR' ERR; exec builtin nosuch; echo no", "", "bash: builtin: nosuch: not a shell builtin\n", 1],
    ["trap 'echo NO_EXIT' EXIT; exec builtin caller; echo no", "", "bash: caller: command not found\n", 127],
    ["exec builtin echo ok; echo no", "ok\n", "", 0],
    ["exec command nosuch; echo no", "", "bash: nosuch: command not found\n", 127],
  ];
  for (const [script, stdout, stderr, exitCode] of steps) {
    const r = await new Bash().exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [stdout, stderr, exitCode], script);
  }
});

test("L6a-4 mapfile reads and advances the selected descriptor", async () => {
  const script = "printf 'one\\ntwo\\nthree\\n' >/f; exec 3</f; mapfile -t -n 2 -u 3 part; read -u 3 rest; echo \"${part[*]}|$rest\"";
  assert.deepEqual(await run(script), ["one two|three\n", "", 0]);
  assert.deepEqual(await run("printf 'a\\nb\\n' >/f; exec 4</f; readarray -t -u 4 all; echo \"${#all[@]}\""), ["2\n", "", 0]);
  assert.deepEqual(await run("mapfile -u; echo m0:$?; mapfile -u -1 a; echo e1:$?; mapfile -u abc a; echo e2:$?; mapfile -u 1 a; echo e3:$?; mapfile -u 9 a; echo e4:$?"), [
    "m0:2\ne1:1\ne2:1\ne3:1\ne4:1\n",
    "bash: mapfile: -u: option requires an argument\nbash: mapfile: -1: invalid file descriptor specification\nbash: mapfile: abc: invalid file descriptor specification\nbash: mapfile: read error: 1: Bad file descriptor\nbash: mapfile: 9: invalid file descriptor: Bad file descriptor\n",
    0,
  ]);
});

test("L6a-4 resolves stream destinations before reading", async () => {
  const script = "(readonly R=keep; declare -n nr=R; read nr <<< hack; echo no); echo rd:$?; (readonly -a RA=(keep); declare -n nr=RA; read -a nr <<< hack; echo no); echo ra:$?; (readonly -a RA=(keep); declare -n nr=RA; mapfile nr <<< hack; echo no); echo mf:$?; dest=old; declare -n nr=dest; read nr <<< new; echo \"dest=$dest\"";
  assert.deepEqual(await run(script), ["rd:1\nra:1\nmf:1\ndest=new\n",
    "bash: R: readonly variable\nbash: RA: readonly variable\nmapfile: RA: readonly variable\n", 0]);
  assert.deepEqual(await run("declare -n c1=c2 c2=c1; read c1 <<< x; echo r:$?; mapfile c1 <<< x; echo m:$?"), [
    "r:1\nm:1\n", "bash: c1: circular name reference\nbash: c1: circular name reference\n", 0,
  ]);
  assert.deepEqual(await run("declare -n e=''; read e <<< x; echo r:$?; mapfile e <<< x; echo m:$?"), [
    "r:1\nm:1\n", "bash: read: `': not a valid identifier\nmapfile: : not a valid identifier\n", 0,
  ]);
});

test("L6a-4 stream permissions follow the actual descriptor", async () => {
  const script = "printf 'from1\\n' >/f; { read -u 1 x; echo \"r1:$?:[$x]\" >&2; } 1</f; (exec 0<&-; read x; echo \"c0:$?\"; read -u 0 y; echo \"u0:$?\"; mapfile m; echo \"m0:$?\"); printf 'a\\nb\\n' >/two; exec 3</two; exec 4</two; read -u 3 p; read -u 4 q; echo \"indep:$p|$q\"";
  assert.deepEqual(await run(script), ["c0:1\nu0:1\nm0:1\nindep:a|a\n",
    "r1:0:[from1]\nbash: read: read error: 0: Bad file descriptor\nbash: read: 0: invalid file descriptor: Bad file descriptor\nbash: mapfile: read error: 0: Bad file descriptor\n", 0]);
});

test("L6a-4 character counts agree across input kinds", async () => {
  const script = "printf 'éx\\n' | { read -N 1 a; read -r b; echo \"pipe:[$a][$b]\"; }; read -rn 1 c <<< 'éx'; echo \"hs:[$c]\"; printf '😀z\\n' >/u; exec 3</u; read -N 1 -u 3 d; read -r -u 3 e; echo \"astral:[$d][$e]\"";
  assert.deepEqual(await run(script), ["pipe:[é][x]\nhs:[é]\nastral:[😀][z]\n", "", 0]);
});

test("L6a-4 scalar read updates an existing array's first element", async () => {
  const script = "declare -A m=([k]=keep); read m <<< x; echo \"[$m|${m[0]-u}|${m[k]}|${#m[@]}]\"; read v m <<< 'p q'; echo \"[$v|${m[0]}|${#m[@]}]\"; a=(1 2 3); read a <<< y; echo \"[$a|${a[0]}|${a[1]}|${#a[@]}]\"";
  assert.deepEqual(await run(script), ["[x|x|keep|2]\n[p|q|2]\n[y|y|2|3]\n", "", 0]);
});

test("l6a/38-mapfile-errors (V102): an origin whose last index passes MAX_SAFE_INT is rejected", async () => {
  // The safe bound is the last assigned index, so origin + records - 1 must stay within it.
  assert.deepEqual(
    await run('a=(keep); mapfile -t -O 9007199254740990 a <<< x; echo "s:$?:n:${#a[@]}:last:${a[9007199254740990]-u}:first:${a[0]-u}"'),
    ["s:0:n:2:last:x:first:keep\n", "", 0],
  );
  assert.deepEqual(
    await run('mapfile -t -O 9007199254740991 a <<< x; echo "s:$?:n:${#a[@]}:last:${a[9007199254740991]-u}"'),
    ["s:0:n:1:last:x\n", "", 0],
  );
  assert.deepEqual(
    await run('a=(keep); mapfile -t -O 9007199254740991 a <<< $\'1\\n2\'; echo "s:$?:n:${#a[@]}:first:${a[0]-u}"'),
    ["s:1:n:1:first:keep\n", "mapfile: invalid array origin\n", 0],
  );
  assert.deepEqual(await run('mapfile -O -1 a; echo "neg:$?"; mapfile -O 99999999999999999 a; echo "big:$?"'), [
    "neg:1\nbig:1\n",
    "mapfile: invalid array origin\nmapfile: invalid array origin\n",
    0,
  ]);
});
