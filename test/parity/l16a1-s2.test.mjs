import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import shell from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";
import { scanCommandFiles } from "../../tools/build.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s2");

test("S2 fixtures pin nine fixed blocks and the supplied inputs", () => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ id }) => id), ["l16a1-s2/11-lengths", "l16a1-s2/12-matches"]);
  for (const entry of cases) {
    const file = join(casesDir, entry.snapRel + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.case, entry.id);
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.status, "recorded");
    assert.equal(snap.steps.length, entry.obj.steps.length);
    for (const [i, { script, stdin }] of entry.obj.steps.entries()) {
      const input = stdin ?? (script.includes("/dev/null") ? "" : entry.obj.files["/f"]);
      const size = typeof input === "string" ? Buffer.byteLength(input) : Buffer.from(input.base64, "base64").length;
      const member = Buffer.from(snap.steps[i].stdout, "base64");
      const xfl = script.includes("-1c") ? 4 : script.includes("-9c") ? 2 : 0;
      assert.deepEqual([...member.subarray(0, 10)], [31, 139, 8, 0, 0, 0, 0, 0, xfl, 3]);
      assert.equal(member[10] & 7, 3);
      assert.equal(member.readUInt32LE(member.length - 4), size);
    }
  }
});

// Native tests compare all raw bytes. S5 enables strict replay, including
// missing-command failures if the built registry ever falls behind the source.
const registered = scanCommandFiles(path("../../kernel/src/cmd")).includes("gzip");
defineParityTests({
  adapter: registered ? shell : {
    ...shell,
    async create() {
      throw Object.assign(new Error("Shell replay requires S5 gzip registration"), { code: "UNSUPPORTED" });
    },
  },
  casesDir,
  snapshotsDir: casesDir,
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l16a1-s2.json"),
});
