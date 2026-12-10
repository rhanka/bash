// L6a-1 parity replay (declare/typeset, local, readonly, export) + direct Group D assertions (V31–V34).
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

test("l6a/43-div-declare-g-shadowed-local (V31): declare -g updates the hidden global", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "g=orig; outer(){ local g=outer_loc; inner; echo \"outer:$g\"; }; inner(){ local g=inner_loc; declare -g g=newglob; declare -g g+=_tail; echo \"inner:$g\"; }; outer; echo \"top:$g\"; arr=(a); f(){ local -a arr=(loc); declare -g -a arr=(glob1 glob2); echo \"in:${arr[*]}\"; }; f; echo \"out:${arr[*]}\"",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["inner:inner_loc\nouter:outer_loc\ntop:newglob_tail\nin:loc\nout:glob1 glob2\n", "", 0]);
});

test("l6a/44-div-nameref-readonly-and-cycles (V32): readonly referent fatal, cycle recoverable", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "(readonly R=keep; declare -n nr=R; declare nr=hack; echo no); echo d:$?; (readonly R=keep; declare -n nr=R; export nr=hack; echo no); echo x:$?; (readonly R=keep; declare -n nr=R; readonly nr=hack; echo no); echo r:$?; dest=old; declare -n nr=dest; export nr=new; echo \"dest=$dest\"; declare -n c1=c2 c2=c1; declare c1=x; echo cyc:$?",
  );
  assert.deepEqual(
    [r.stdout, r.stderr, r.exitCode],
    [
      "d:1\nx:1\nr:1\ndest=new\ncyc:1\n",
      "bash: R: readonly variable\nbash: R: readonly variable\nbash: R: readonly variable\nbash: c1: circular name reference\n",
      0,
    ],
  );
});

test("l6a/48-div-cap-decl-export-append (V33): declaration caps exit 126 with rollback", async () => {
  const capped = () =>
    new Bash({
      executionLimitProfile: "normal",
      executionLimits: { maxStringLength: 16, maxArrayElements: 3 },
      env: { x: "0123456789", d: "0123456789" },
    });
  const r0 = await capped().exec("keep=ok; export y=changed x+=abcdefg");
  assert.deepEqual([r0.stdout, r0.stderr, r0.exitCode], ["", "bash: export: string length limit exceeded (16 bytes)\n", 126]);
  assert.equal(r0.env.keep, "ok");
  assert.equal(r0.env.y, undefined);
  assert.equal(r0.env.x, "0123456789");
  const r1 = await capped().exec("declare d+=abcdefg");
  assert.deepEqual([r1.stderr, r1.exitCode], ["bash: declare: string length limit exceeded (16 bytes)\n", 126]);
  assert.equal(r1.env.d, "0123456789");
  const r2 = await capped().exec("f(){ local l=0123456789; local l+=abcdefg; }; f");
  assert.deepEqual([r2.stdout, r2.stderr, r2.exitCode], ["", "bash: local: string length limit exceeded (16 bytes)\n", 126]);
  const r3 = await capped().exec("readonly r=0123456789; readonly r+=abcdefg");
  assert.deepEqual([r3.stderr, r3.exitCode], ["bash: readonly: string length limit exceeded (16 bytes)\n", 126]);
  const r4 = await capped().exec("keep=ok; declare -a a=(1 2 3 4)");
  assert.deepEqual([r4.stderr, r4.exitCode], ["bash: array element limit exceeded (3)\n", 126]);
  assert.equal(r4.env.keep, "ok");
  const r5 = await capped().exec("keep=ok; f(){ local -a a=(1 2 3 4); }; f");
  assert.deepEqual([r5.stderr, r5.exitCode], ["bash: array element limit exceeded (3)\n", 126]);
  assert.equal(r5.env.keep, "ok");
  const r6 = await capped().exec("keep=ok; readonly -a a=(1 2 3 4)");
  assert.deepEqual([r6.stderr, r6.exitCode], ["bash: array element limit exceeded (3)\n", 126]);
  assert.equal(r6.env.keep, "ok");
});

test("l6a/04b-declare-f-listings-deferred (V35): -f/-F rejected as unknown, no side effects", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "alpha(){ :; }; declare -f alpha missing; echo \"m:$?|[${alpha-u}|${missing-u}]\"; declare -F alpha; echo \"f:$?|[${alpha-u}]\"; declare +f +F >/dev/null; echo done:$?",
  );
  assert.deepEqual(
    [r.stdout, r.stderr, r.exitCode],
    ["m:2|[u|u]\nf:2|[u]\ndone:0\n", "bash: typeset: -f: invalid option\nbash: typeset: -F: invalid option\n", 0],
  );
});

test("l6a/05b-assoc-decl-subscript (V36): associative declaration subscripts keep the raw key", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "declare -A m=(); declare m[kk]=vv; echo \"kk:${m[kk]}|${m[0]-none}\"; declare m[kk]+=tail; echo \"app:${m[kk]}\"; declare -A n[kk]=nv; echo \"n:${n[kk]}\"; declare -a a=(); declare a[1+2]=iv; echo \"idx:${a[3]}\"",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["kk:vv|none\napp:vvtail\nn:nv\nidx:iv\n", "", 0]);
});

test("l6a/02-declare-print-arrays-filters (V37): declare -p rejected, bare -a/-A listings deferred", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "declare -a pi=([0]=a [5]='b c'); echo \"pi:${pi[0]}|${pi[5]}\"; declare -p pi; echo \"p:$?\"; declare -a; echo \"a:$?\"; declare -A; echo \"A:$?\"",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["pi:a|b c\np:2\na:0\nA:0\n", "bash: typeset: -p: invalid option\n", 0]);
});

test("l6a/01-declare-print-scalars (V38): bare declare/readonly/export listings deferred", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "s1=x; declare; echo \"d:$?|$s1\"; ro=v; readonly; echo \"r:$?|$ro\"; export EX=1; export; echo \"e:$?|$EX\"",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["d:0|x\nr:0|v\ne:0|1\n", "", 0]);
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
