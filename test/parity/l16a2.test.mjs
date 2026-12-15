// L16a-2 `diff` parity replay (cases 01-20 and the review-r1 additions 27-28 strict) and Group D positive/negative controls (21-23, 26).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a2");
const reportPath = path("../../tmp/parity-report-l16a2.json");

const EXCLUSIONS = {
  divergences: {
    "V-L16a2-1": "V-L16a2-1: byte preservation (retain leading UTF-8 BOM and raw invalid UTF-8 bytes)",
    "V-L16a2-2": "V-L16a2-2: Unicode case context (shared uniq Final_Sigma ignorable set excludes U+200B)",
    "V-L16a2-3": "V-L16a2-3: astral short option (emit complete UTF-8 scalar instead of UTF-16 surrogate)",
  },
  cases: {},
};

const { cases, invalid } = loadCases(casesDir);
const outcomes = [];
for (const entry of cases) {
  test(entry.id, async (t) => {
    const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: EXCLUSIONS });
    outcomes.push(o);
    if (o.status === "failed") throw new Error(o.message);
    if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
    else if (o.status === "not-covered") t.skip("not covered");
  });
}

test("l16a2 parity report", () => {
  const report = buildReport(outcomes, invalid);
  writeReport(report, reportPath);
  assert.equal(report.failed, 0);
  assert.equal(report.notCovered, 0);
  assert.equal(report.cases, 26);
  assert.equal(report.passed, 22);
});

async function runCaseDirect(file, expected) {
  const obj = JSON.parse(readFileSync(path(`../cases/l16a2/${file}`), "utf8"));
  const snap = JSON.parse(readFileSync(path(`../cases/l16a2/${file.replace(".case.json", ".snap.json")}`), "utf8"));
  const files = Object.fromEntries(Object.entries(obj.files ?? {}).map(([k, v]) => [k, typeof v === "string" ? v : Buffer.from(v.base64, "base64")]));
  const bash = new Bash({ executionLimitProfile: "normal", cwd: obj.cwd ?? "/", files });
  for (let i = 0; i < obj.steps.length; i++) {
    const r = await bash.exec(obj.steps[i].script);
    const [out, err, code] = expected[i] ?? [snap.steps[i].stdout, snap.steps[i].stderr, snap.steps[i].exitCode];
    assert.deepEqual([r.stdout, r.stderr, r.exitCode, r.env["?"]], [out, err, code, String(code)], `${obj.id} step ${i}`);
  }
  return bash;
}

test("l16a2/21-bom positive control (V-L16a2-1)", () =>
  runCaseDirect("21-bom.case.json", [["1c1\n< \uFEFFa\n---\n> a\n", "", 1], ["", "", 0]]));

test("l16a2/22-invalid-utf8 positive control and byte-stdin (V-L16a2-1)", async () => {
  const want = Buffer.from([0x31, 0x63, 0x31, 0x0a, 0x3c, 0x20, 0xff, 0x0a, 0x2d, 0x2d, 0x2d, 0x0a, 0x3e, 0x20, 0xfe, 0x0a]);
  const bash = await runCaseDirect("22-invalid-utf8.case.json", [[want.toString("latin1"), "", 1], ["", "", 0]]);
  const redir = await bash.exec("diff bad1 bad2 > /out");
  assert.equal(redir.exitCode, 1);
  assert.deepEqual(Buffer.from(await bash.fs.readFileBuffer("/out")), want);
  const sin = await bash.exec("diff - bad2", { stdin: "\xff\n", stdinKind: "bytes" });
  assert.equal(sin.exitCode, 1);
  assert.deepEqual(Buffer.from(sin.stdout, "latin1"), want);
  const sinEq = await bash.exec("diff - bad1", { stdin: "\xff\n", stdinKind: "bytes" });
  assert.deepEqual([sinEq.stdout, sinEq.stderr, sinEq.exitCode], ["", "", 0]);
});

test("l16a2/23-sigma-boundary positive control (V-L16a2-2)", () =>
  runCaseDirect("23-sigma-boundary.case.json", [["1c1\n< AΣ\u200bB\n---\n> aσ\u200bb\n", "", 1], ["", "", 0]]));

test("l16a2/26-astral-option positive control (V-L16a2-3)", () =>
  runCaseDirect("26-astral-option.case.json", [["", "diff: invalid option -- '😀'\n", 1]]));

test("l16a2 Group D negative controls (strict replay fails on exact divergent paths)", async () => {
  const expectedPaths = {
    "l16a2/21-bom": ["steps[0].env[\"?\"]", "steps[0].exitCode", "steps[0].stdout"],
    "l16a2/22-invalid-utf8": ["steps[0].env[\"?\"]", "steps[0].exitCode", "steps[0].stdout"],
    "l16a2/23-sigma-boundary": ["steps[0].env[\"?\"]", "steps[0].exitCode", "steps[0].stdout"],
    "l16a2/26-astral-option": ["steps[0].stderr"],
  };
  for (const [id, paths] of Object.entries(expectedPaths)) {
    const entry = cases.find((c) => c.id === id);
    assert.ok(entry, id);
    const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: { divergences: {}, cases: {} } });
    assert.equal(o.status, "failed", id);
    assert.deepEqual([...o.paths].sort(), [...paths].sort(), id);
  }
});
