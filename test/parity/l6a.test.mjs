// L6a-1 parity replay (declare/typeset) + direct Group D assertions (V35, V37, V38).
// local, declaration array operands and nameref resolution on declaration writes move to
// tmp/local-array-followup.patch (V32, V34, V36, V39, V40, V41 deferred to L6a-1b);
// readonly/export L6a semantics move to tmp/readonly-export-followup.patch;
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

test("l6a/04b-declare-f-listings-deferred (V35): -f/-F rejected as unknown, no side effects", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "alpha(){ :; }; declare -f alpha missing; echo \"m:$?|[${alpha-u}|${missing-u}]\"; declare -F alpha; echo \"f:$?|[${alpha-u}]\"; declare +f +F >/dev/null; echo done:$?",
  );
  assert.deepEqual(
    [r.stdout, r.stderr, r.exitCode],
    ["m:2|[u|u]\nf:2|[u]\ndone:0\n", "bash: typeset: -f: invalid option\nbash: typeset: -F: invalid option\n", 0],
  );
});

test("l6a/02-declare-print-arrays-filters (V37): declare -p rejected, bare -a/-A listings deferred", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "declare -a pi=([0]=a [5]='b c'); echo \"pi:${pi[0]}|${pi[5]}\"; declare -p pi; echo \"p:$?\"; declare -a; echo \"a:$?\"; declare -A; echo \"A:$?\"",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["pi:a|b c\np:2\na:0\nA:0\n", "bash: typeset: -p: invalid option\n", 0]);
});

test("l6a/01-declare-print-scalars (V38): bare declare listings deferred", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec("s1=x; declare; echo \"d:$?|$s1\"");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["d:0|x\n", "", 0]);
});
