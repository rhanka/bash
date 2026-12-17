import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";
import { decide, validate } from "../../host/core/net-policy.js";
import { MethodNotAllowedError, NetworkAccessDeniedError } from "../../host/core/net-errors.js";

const snapshotsDir = fileURLToPath(new URL("../cases/l16b-s1", import.meta.url));
const { cases, invalid } = loadCases(snapshotsDir);
assert.deepEqual(invalid, []);
assert.deepEqual(cases.map(c => c.name), ["01-deny", "02-prefix"]);

test(cases[0].id, async () => {
  const outcome = await evaluateCase({ adapter, entry: cases[0], snapshotsDir, exclusions: {} });
  assert.equal(outcome.status, "passed", outcome.message);
});

// N9 replays the granted command end to end. Here check every policy decision
// without issuing a request or simulating the fixture's response.
test(cases[1].id + " (policy)", () => {
  const { id, hash, name, obj } = cases[1];
  const file = snapshotsDir + "/" + name + ".snap.json";
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, id);
  assert.equal(snap.caseHash, hash);
  assert.equal(snap.status, "recorded");
  assert.equal(snap.steps.length, obj.steps.length);
  const policy = validate(obj.engine.network);
  for (const [i, { script }] of obj.steps.entries()) {
    const args = script.split(" ");
    const method = args.includes("-I") ? "HEAD" : args.includes("-X") ? args[args.indexOf("-X") + 1] : "GET";
    const result = decide(policy, args.at(-1), method);
    const { exitCode, stderr } = snap.steps[i];
    if (exitCode === 0) {
      assert.equal(result, policy.allowedUrlPrefixes[0], script);
    } else {
      assert.ok(exitCode === 7 || exitCode === 3, script);
      assert.ok(result instanceof (exitCode === 7 ? NetworkAccessDeniedError : MethodNotAllowedError), script);
      assert.equal(stderr, args.includes("-s") ? "" : `curl: (${exitCode}) ${result.message}\n`, script);
    }
  }
});
