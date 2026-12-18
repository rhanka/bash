import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16b-s5");

// N9 owns the single loopback fixture and strict shell replay across all L16b
// directories. The native curl_args tests stop at the network or file handoff.
test("l16b-s5/08-parse pins all native probes and exact help bytes", () => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(c => c.id), ["l16b-s5/08-parse"]);
  const [entry] = cases;
  const file = join(casesDir, entry.snapRel + ".snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.fs, {});

  const base = "http://127.0.0.1:47301/v1";
  assert.deepEqual(entry.obj.engine.network.allowedUrlPrefixes, [base]);
  assert.deepEqual(entry.obj.steps.map(s => s.script), [
    "curl --help", "curl", "curl --bad", "curl -X", "curl bad",
    `curl --max-time bad ${base}/ok`, "curl -o", "curl -Z", `curl -d @missing ${base}/echo`,
  ]);
  assert.deepEqual(snap.steps.map(s => s.exitCode), [0, 2, 1, 2, 7, 0, 2, 1, 1]);
  for (const step of snap.steps) assert.deepEqual(step.env, { "?": String(step.exitCode) });

  const source = readFileSync(path("../../kernel/src/cmd/parts/curl_args.rs"), "utf8");
  const help = source.match(/pub const HELP: &str = "([^"]*)";/)?.[1];
  assert.equal(help?.replaceAll("\\x20", " "), snap.steps[0].stdout);
  assert.ok(snap.steps[4].stderr.endsWith("https://bad\n"));
  assert.equal(snap.steps[5].stdout, "ok\n");
  assert.ok(snap.steps[8].stderr.endsWith("open '/home/user/missing'\n"));
});
