// L5-2 end-to-end tests: `case` (rows 2, 3), `[[ ]]` (UTF-16 </>, `=~` + BASH_REMATCH row 10,
// arithmetic + fallback, unary/binary file predicates on VFS & host mounts, V10, coverage).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, InMemoryFs, MountableFs } from "@sentropic/bash";

const run = (script, opts) => new Bash(opts).exec(script).then((r) => [r.stdout, r.stderr, r.exitCode]);

const CASES = [
  [
    "case-basic-terminators",
    "for w in a b zz ''; do case $w in a) echo A;& b) echo B;;& *) echo star;; esac; done; case q in x) ;; esac; echo none:$?; case a in a) ;; esac; echo empty:$?",
    "A\nB\nstar\nB\nstar\nstar\nstar\nnone:0\nempty:0\n",
  ],
  [
    "case-patterns-quoting",
    `p='a*'; for w in abc 'a*' zzz; do case $w in "$p") echo lit;; $p) echo glob;; *) echo none;; esac; done`,
    "glob\nlit\nnone\n",
  ],
  [
    "case-classes-extglob-nocase",
    "case b in [^a]) echo caret;; esac; case a in [^a]) echo no;; [ab]) echo set;; esac; case '😀' in ?) echo emoji1;; ??) echo emoji2;; esac; shopt -s extglob nocasematch; case FOO.TXT in @(*.txt|*.md)) echo ext;; esac",
    "caret\nset\nemoji1\next\n",
  ],
  [
    "div-case-quoting",
    "case axxb in a'*'b) echo mixed;; *) echo no-mixed;; esac; case 'a*b' in a'*'b) echo lit;; esac",
    "no-mixed\nlit\n",
  ],
  [
    "div-case-brackets",
    "case b in [!a]) echo neg;; esac; case a in [!a]) echo bad;; *) echo ok;; esac; case ']' in []a]) echo br;; esac; case x in [!]]) echo notbr;; esac",
    "neg\nok\nbr\nnotbr\n",
  ],
  [
    "cond-string-pattern",
    `x=abc; [[ $x == a* ]] && echo 1; [[ $x == "a*" ]] || echo 2; [[ $x = a?c && $x != b* ]] && echo 3; [[ ! -z $x && -n $x || nope ]] && echo 4; [[ b < c && ! ( a > b ) ]] && echo 5`,
    "1\n2\n3\n4\n5\n",
  ],
  [
    "cond-extglob-always-nocase",
    "[[ foo.md == @(*.txt|*.md) ]] && echo ext; shopt -s extglob; [[ !(empty) ]] && echo notgrp; shopt -u extglob; shopt -s nocasematch; [[ ABC == abc ]] && echo nc; [[ ABC =~ ^a ]] && echo re",
    "ext\nnotgrp\nnc\nre\n",
  ],
  [
    "cond-arith-operands",
    "[[ 1+1 -eq 2 ]]; echo $?; [[ 010 -eq 8 && 0x10 -ne 10 && 2#101 -gt 4 && 3 -ge 3 && 2 -le 2 ]]; echo $?; [[ abc -eq 0 ]]; echo $?; [[ 1/0 -eq 1 ]]; echo $?; set -u; [[ nope -lt 1 ]]; echo $?",
    "0\n0\n0\n0\n0\n",
  ],
  [
    "cond-utf16-ordering",
    "u_bmp=$'\\uff01'; u_sup=$'\\U0001f600'; u_lat=$'\\u00e9'; [[ $u_bmp > $u_sup ]]; echo bmp_gt_sup:$?; [[ $u_bmp < $u_sup ]]; echo bmp_lt_sup:$?; [[ $u_lat > z ]]; echo lat_gt_z:$?; [[ $'\\ue000' > $'\\U00010000' ]]; echo pua_gt_linb:$?",
    "bmp_gt_sup:0\nbmp_lt_sup:1\nlat_gt_z:0\npua_gt_linb:0\n",
  ],
  [
    "resumable-pattern-and-regex",
    `case $(echo ab) in $(echo 'a*')*) echo c1;; esac; [[ 'a.b' =~ "$(echo 'a.b')" ]] && echo r1; [[ 'axb' =~ ^$(echo 'a.b')$ ]] && echo r2`,
    "c1\nr1\nr2\n",
  ],
];

for (const [name, script, stdout] of CASES) {
  test(`l5/${name}`, async () => {
    assert.deepEqual(await run(script), [stdout, "", 0]);
  });
}

test("l5/case-nounset-script-level", async () => {
  assert.deepEqual(await run("set -u; case $u in *) echo no;; esac; echo after"), ["", "bash: u: unbound variable\n", 1]);
});

test("l5/cond-regex-rematch", async () => {
  const script = `s='key=val'; [[ $s =~ ^([a-z]+)=(v.*)$ ]] && echo "\${BASH_REMATCH[0]}|\${BASH_REMATCH[1]}|\${BASH_REMATCH[2]}"; [[ abc =~ ^"a.c"$ ]]; echo mixed:$?; [[ 'a b' =~ '^(a b)$' ]]; echo quoted:$?; [[ x =~ (a)?x ]]; echo "[\${BASH_REMATCH[1]}]"; [[ a =~ ([) ]]; echo bad:$?:\${#BASH_REMATCH[@]}; br='^(a)b\\1$'; [[ aba =~ $br ]]; echo backref:$?; [[ '😀' =~ ^.$ ]]; echo uni:$?`;
  const err = "bash: conditional expression: syntax error in regular expression\n";
  assert.deepEqual(await run(script), ["key=val|key|val\nmixed:0\nquoted:1\n[]\nbad:1:0\nbackref:2\nuni:0\n", err, 0]);
});

test("l5/cond-var-and-option-tests", async () => {
  const script = "a=(1 2); declare -A m=([k]=v); x=; [[ -v x && -v a[1] && ! -v a[5] && -v m[k] && -v a ]] && echo v; [[ -v a[-9] ]]; echo neg:$?; set -euo pipefail -x -C -f; [[ -o errexit && -o e && -o nounset && -o u && -o pipefail && -o xtrace && -o x ]] && echo on7; set +x +e +u; [[ -o noclobber || -o noglob || -o posix || -o unknown ]]; echo off:$?; [[ -R x ]]; echo R:$?";
  assert.deepEqual(await run(script), ["v\nneg:1\non7\noff:1\nR:1\n", "bash: line 1: a: bad array subscript\n+ echo on7\n+ set +x +e +u\n", 0]);
});

test("l5/cond-nounset-and-errors", async () => {
  assert.deepEqual(await run("set -u; [[ $nope ]]; echo after:$?"), ["after:2\n", "bash: conditional expression: nope: unbound variable\n", 0]);
  assert.deepEqual(await run("[[ -n ${x:?boom} ]]; echo after:$?"), ["after:2\n", "bash: conditional expression: exit\n", 0]);
  assert.deepEqual(await run("[[ -n ${#x:1} ]]; echo after:$?"), ["after:2\n", "bash: conditional expression: x\n", 0]);
  assert.deepEqual(await run("[[ $((1/0)) ]]; echo after:$?"), ["after:1\n", "bash: conditional expression: division by 0\n", 0]);
});

test("l5/cond-parse-errors", async () => {
  const expected = [
    ["[[ -f ]]", "bash: syntax error: Parse error at 1:7: Expected operand after -f\n"],
    ["[[ -f < ]]", "bash: syntax error: Parse error at 1:7: unexpected argument `<' to conditional unary operator\n"],
    ["[[ =~ x ]]", "bash: syntax error: Parse error at 1:7: Expected DBRACK_END, got NAME\n"],
    ["[[ a =~ ]]", "bash: syntax error: Parse error at 1:9: Expected regex pattern after =~\n"],
  ];
  for (const [s, err] of expected) {
    assert.deepEqual(await run(s), ["", err, 2], s);
  }
  assert.deepEqual(await run("[[ -f < b ]]"), ["", "", 0]);
});

test("l5/cond-file-predicates across VFS and host mounts", async () => {
  async function seed(fs) {
    await fs.mkdir("/w/d", { recursive: true });
    await fs.writeFile("/w/f", "x");
    await fs.chmod("/w/f", 0o6755);
    await fs.utimes("/w/f", new Date(5000), new Date(5000));
    await fs.writeFile("/w/e", "");
    await fs.chmod("/w/e", 0o444);
    await fs.utimes("/w/e", new Date(1000), new Date(1000));
    await fs.symlink("/w/f", "/w/l");
    return fs;
  }
  const modes = [
    ["vfs", new Bash({ files: { "/w/f": { content: "x", mode: 0o6755, mtime: new Date(5000) }, "/w/e": { content: "", mode: 0o444, mtime: new Date(1000) }, "/w/d/k": "" }, cwd: "/w" }), ""],
    ["host-memfs", new Bash({ fs: await seed(new InMemoryFs()), cwd: "/w" }), ""],
    ["mountable", new Bash({ fs: new MountableFs({ mounts: [{ mountPoint: "/m", filesystem: await seed(new InMemoryFs()) }] }), cwd: "/m/w" }), ""],
  ];
  for (const [label, b] of modes) {
    const r = await b.exec(
      "[[ -a f && -e f && -f f && -s f && -r f && -w f && -x f && -u f && -g f && -O f && -G f && -N f ]] && echo f; " +
      "[[ -r e && ! -w e && ! -x e && ! -s e && -d d && f -nt e && e -ot f && f -ef f && ! ( f -ef e ) ]] && echo e; " +
      "[[ -c /dev/null && -c /dev/zero && -c /dev/urandom && ! -b f && ! -p f && ! -S f && ! -t 0 && ! -R f ]] && echo d",
    );
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["f\ne\nd\n", "", 0], label);
  }
});

test("l5/cond-coverage-kinds", async () => {
  const hits = [];
  const r = await new Bash({ coverage: { hit: (f) => hits.push(f) } }).exec("[[ a ]]; case x in x) [[ b ]];; esac");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "", 0]);
  assert.deepEqual(hits, ["bash:cmd:ConditionalCommand", "bash:cmd:Case", "bash:cmd:ConditionalCommand"]);
});

test("l5/case-extglob-depth and div-rematch-array-cap", async () => {
  const r1 = await new Bash({ executionLimits: { maxCallDepth: 3 } }).exec(
    "shopt -s extglob; case a in @(@(@(@(@(a)))))) echo m;; *) echo none;; esac; echo s:$?; [[ a == @(@(@(@(@(a))))) ]]; echo c:$?",
  );
  assert.deepEqual([r1.stdout, r1.stderr, r1.exitCode], ["none\ns:0\nc:1\n", "", 0]);
  const r2 = await new Bash({ executionLimits: { maxArrayElements: 3 } }).exec("p='(a)(b)(c)(d)'; [[ abcd =~ $p ]]; echo unreachable");
  assert.deepEqual([r2.stdout, r2.exitCode], ["", 126]);
  assert.equal(r2.stderr, "bash: array element limit exceeded (3)\n");
});
