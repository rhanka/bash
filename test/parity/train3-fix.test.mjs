import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { compare, formatDiffs } from "../../harness/parity/compare.mjs";
import { runCase } from "../../harness/parity/run.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const casesDir = fileURLToPath(new URL("../cases/l6b1", import.meta.url));
const { cases } = loadCases(casesDir);
const exceptions = [
  ["test-file-unary-matrix", /^(?:-a|-d|-e|-r|-w|-x|-O|-G|-N)\/:0$/gm, 9],
  ["test-bracket-invalid-integer", /^(?:arithmetic|name):2$/gm, 2],
];

for (const [name, lines, count] of exceptions) {
  test(`l6b1/${name} with main's predicate statuses`, async () => {
    const entry = cases.find((candidate) => candidate.id === `l6b1/${name}`);
    assert.ok(entry, `missing case ${name}`);
    const snapshot = JSON.parse(readFileSync(join(casesDir, `${name}.snap.json`), "utf8"));
    assert.equal(snapshot.case, entry.id);
    assert.equal(snapshot.caseHash, entry.hash);
    assert.equal(snapshot.steps.length, 1);

    const [step] = snapshot.steps;
    assert.equal([...step.stdout.matchAll(lines)].length, count);
    step.stdout = step.stdout.replace(lines, (line) => line.slice(0, -1) + "1");

    const result = await runCase(adapter, entry.obj);
    assert.equal(result.outcome, "ok", JSON.stringify(result.defect));
    const expected = { steps: snapshot.steps, fs: snapshot.fs };
    if (Object.hasOwn(snapshot, "coverage")) expected.coverage = snapshot.coverage;
    const diffs = compare(expected, result.result);
    assert.equal(diffs.length, 0, formatDiffs(diffs));
  });
}
