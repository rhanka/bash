import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";
import { scanCommandFiles } from "../../tools/build.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s8");
const { cases, invalid } = loadCases(casesDir);
const registered = scanCommandFiles(path("../../kernel/src/cmd")).includes("tar");
const directory = { kind: "directory", mode: 0o755 };
const file = (text) => ({ kind: "file", mode: 0o644, content: { base64: Buffer.from(text).toString("base64") } });

test("A8 native extraction inputs and observations match cases 24–26", (t) => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map((c) => c.id), ["l16a1-s8/24-extract", "l16a1-s8/25-keep", "l16a1-s8/26-links"]);
  for (const c of cases) {
    const name = join(casesDir, c.snapRel + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(name, "utf8")), name);
    assert.equal(snap.case, c.id);
    assert.equal(snap.caseHash, c.hash);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.deepEqual(c.obj.files, { "/d/a": "A", "/d/b.txt": "beta", "/d/n/i": "I", "/x": "X" });
    const keep = c.id.endsWith("25-keep");
    const links = c.id.endsWith("26-links");
    const dest = links ? "/out/d" : "/out";
    const fs = keep ? { "/d/a": file("changed\n") } : {
      "/out": directory, [dest + "/a"]: file("A"), [dest + "/b.txt"]: file("beta"),
      [dest + "/n"]: directory, [dest + "/n/i"]: file("I"),
    };
    if (links) {
      fs["/d/link"] = { kind: "symlink", target: "a" };
      fs[dest] = directory;
      fs[dest + "/link"] = file("A");
    }
    assert.deepEqual(snap.fs, fs);
    const stdout = links ? "d/\nd/a\nd/b.txt\nd/link\nd/n/\nd/n/i\n" : keep ? "changed\nA" : "";
    const stderr = links ? "" : keep ? "d/a\n" : "a\nb.txt\nn\nn/i\n";
    assert.deepEqual(snap.steps, [{ env: { "?": "0" }, exitCode: 0, stdout, stderr }]);
  }
  if (!registered) t.diagnostic("A8 tests selected headers natively. A13 registers tar for script replay.");
});

if (registered) {
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir, exclusions: { divergences: {}, cases: {} },
    reportPath: path("../../tmp/parity-report-l16a1-s8.json"),
  });
}
