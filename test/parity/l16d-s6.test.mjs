import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { COMMAND_NAMES } from "../../dist/js/kernel/commands.js";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16d-s6");
const { cases, invalid } = loadCases(casesDir);
const registered = COMMAND_NAMES.includes("rg");

test("L16d S6 pins events and ordered flag coverage", (t) => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map((c) => c.name), ["11-events", "12-controls"]);
  for (const entry of cases) {
    const file = join(casesDir, entry.snapRel + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.steps.length, entry.obj.steps.length);
    if (entry.obj.capture?.coverage) {
      const flags = "-i -s -S -F -w -x -v -c -l -o -m -n -N -A -B -C -g -t -T --hidden --no-ignore";
      assert.deepEqual(snap.coverage.filter((v) => v.startsWith("cmd:flag:rg:")),
        flags.split(" ").map((f) => "cmd:flag:rg:" + f));
    }
  }
  if (!registered) t.diagnostic("Native rg_events tests exercise the sink until R5 registers rg.");
});

if (registered) {
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir,
    exclusions: path("./exclusions.json"),
    reportPath: path("../../tmp/parity-report-l16d-s6.json"),
  });

  test("full rg JSON streams include per-file and global counters", async () => {
    const engine = await adapter.create(cases[0].obj);
    function timing(value) {
      for (const n of [value.secs, value.nanos]) assert.ok(Number.isFinite(n) && n >= 0);
      assert.match(value.human, /^[\d.]+s$/);
    }
    try {
      for (const hit of [true, false]) {
        const script = hit ? "rg --json foo a.js z.ts" : "rg --json xxx z.ts";
        const res = await engine.exec({ script });
        assert.equal(res.exitCode, hit ? 0 : 1);
        assert.equal(res.stderr, "");
        const rows = res.stdout.trimEnd().split("\n").map(JSON.parse);
        assert.deepEqual(rows.map((r) => r.type),
          hit ? ["begin", "match", "match", "match", "end", "summary"] : ["summary"]);
        const summary = rows.at(-1).data;
        timing(summary.elapsed_total);
        const counters = (stats, searches, bytes) => {
          const { elapsed, ...rest } = stats;
          timing(elapsed);
          assert.deepEqual(rest, {
            searches, searches_with_match: Number(hit), bytes_searched: bytes,
            bytes_printed: 0, matched_lines: hit ? 3 : 0, matches: hit ? 3 : 0,
          });
        };
        counters(summary.stats, hit ? 2 : 1, hit ? 26 : 5);
        if (hit) {
          const { path, binary_offset, stats } = rows.at(-2).data;
          assert.deepEqual(path, { text: "a.js" });
          assert.equal(binary_offset, null);
          counters(stats, 1, 21);
        }
      }
    } finally {
      engine.dispose();
    }
  });
}
