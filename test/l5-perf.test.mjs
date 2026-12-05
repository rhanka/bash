// L5 gate 7, slice L5-1 construct: 1 000 function calls with two arguments and one `local`.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";

test("l5 perf: 1 000 function calls with 2 arguments and one local, median <= 25 ms", async () => {
  const bash = new Bash();
  const script = 'f() { local x=$1; s=$x$2; }; for ((i=0;i<1000;i++)); do f a b; done; echo $s';
  const times = [];
  for (let i = 0; i < 8; i++) {
    const t = performance.now();
    const r = await bash.exec(script);
    if (i >= 3) times.push(performance.now() - t);
    assert.equal(r.stdout, "ab\n");
  }
  const ms = times.sort((a, b) => a - b)[2];
  console.log(`# l5-perf function calls: ${ms.toFixed(2)} ms (ceiling 25)`);
  assert.ok(ms <= 25, `${ms.toFixed(2)} ms > 25 ms`);
});
