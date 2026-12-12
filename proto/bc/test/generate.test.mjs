// The generated set G of 3.7: 2,000 scripts per stage inside the stage grammar, plus the 4.5 calibration shapes.
import assert from "node:assert/strict";
import { test } from "node:test";
import { calibration, COMMANDS, KIB64 } from "../tools/calibration.mjs";
import { check, scripts, SEED, TEMPLATES } from "../tools/generate.mjs";
import { runCase } from "../tools/run.mjs";

const STAGES = ["A", "B", "C", "D", "P"];

test("the generator and its seed are committed and deterministic", () => {
  assert.equal(SEED, 20260912);
  for (const stage of STAGES) {
    const a = scripts(stage).scripts.map((s) => s.script);
    const b = scripts(stage).scripts.map((s) => s.script);
    assert.deepEqual(a, b, stage);
    assert.equal(a.length, 2000, stage);
  }
});

test("every script of a stage stays inside its grammar", () => {
  for (const stage of STAGES) {
    for (const s of scripts(stage).scripts) assert.deepEqual(check(stage, s.script), [], `${stage} ${s.script}`);
  }
});

test("every template of a stage is drawn at least once", () => {
  for (const stage of STAGES) {
    const { templates } = scripts(stage);
    assert.equal(templates.length, TEMPLATES[stage].length, stage);
    for (const t of templates) assert.ok(t.drawn > 0, `${stage} ${t.t}`);
  }
});

test("every generated script of every stage runs twice with the same result and side effects", async () => {
  for (const stage of STAGES) {
    const { scripts: list } = scripts(stage);
    assert.equal(list.length, 2000, stage);
    for (const s of list) {
      const c = { id: `${stage.toLowerCase()}/${s.t}`, stage, class: "ok", script: s.script };
      const first = await runCase(c);
      assert.deepEqual(await runCase(c), first, `${stage} ${s.t}: ${s.script}`);
    }
  }
});

test("the calibration set holds the shapes of 4.5", () => {
  const cases = calibration();
  assert.equal(cases.filter((c) => c.id.startsWith("cal/one-line/")).length, COMMANDS.length);
  assert.equal(cases.filter((c) => c.id.startsWith("cal/one-byte-lines/")).length, COMMANDS.length);
  assert.equal(cases.length, 2 * COMMANDS.length + 3);
  for (const c of cases) if (c.stdin) assert.equal(Buffer.byteLength(c.stdin, "latin1"), KIB64, c.id);
});
