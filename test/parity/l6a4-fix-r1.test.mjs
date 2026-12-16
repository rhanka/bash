// L6a-4 fix round 1: scalar destinations converted into arrays by `read`/`mapfile`.
// The recorded cases pin the `3.6.0` shape of the stream-array conversion (a hidden scalar beside the
// array is the authority's own behaviour, V101's sibling). The direct assertion covers the subscript
// conversion instead: a nameref to `a[2]` is resolved in the kernel (P-L6a-6), so the conversion there
// follows the assignment rule and drops the scalar it seeded element 0 from.
import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/l6a4-fix-r1"),
  snapshotsDir: path("../cases/l6a4-fix-r1"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l6a4-fix-r1.json"),
});

test("l6a4-fix-r1/subscript-nameref-conversion: the seeded scalar leaves env", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "a=old; declare -n r='a[2]'; read r <<< z; echo \"$a|${a[0]}|${a[2]}|${#a[@]}\"; a[0]=new; echo \"$a|${a[0]}\"",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["old|old|z|2\nnew|new\n", "", 0]);
});
