// The generated set G of 3.7: 2,000 scripts per stage inside the stage grammar, plus the 4.5 calibration shapes.
import assert from "node:assert/strict";
import { test } from "node:test";
import { calibration, COMMANDS, KIB64 } from "../tools/calibration.mjs";
import { check, FILE_TEMPLATES, scripts, SEED, TEMPLATES } from "../tools/generate.mjs";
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

test("every template of a stage is drawn at least once, and every file template is a real one", () => {
  const named = new Set();
  for (const stage of STAGES) {
    const { templates } = scripts(stage);
    assert.equal(templates.length, TEMPLATES[stage].length, stage);
    for (const t of templates) {
      assert.ok(t.drawn > 0, `${stage} ${t.t}`);
      named.add(t.t);
    }
  }
  for (const t of FILE_TEMPLATES) assert.ok(named.has(t), `${t}: a file template no stage draws`);
});

test("every generated script of every stage runs twice with the same result and side effects", async () => {
  let writes = 0;
  for (const stage of STAGES) {
    const { scripts: list } = scripts(stage);
    assert.equal(list.length, 2000, stage);
    for (const s of list) {
      // 3.7: a generated file case runs with its working directory on the host-mount fixture too.
      const host = FILE_TEMPLATES.has(s.t);
      const c = { id: `${stage.toLowerCase()}/${s.t}`, stage, class: "ok", script: s.script, ...(host ? { host: true, cwd: "/w" } : {}) };
      const first = await runCase(c);
      assert.deepEqual(await runCase(c), first, `${stage} ${s.t}: ${s.script}`);
      if (host) {
        assert.deepEqual(first.vfs, { mount: "host" }, `${stage} ${s.t}: not on the host mount`);
        if (first.hreq?.length) writes++;
      }
    }
  }
  // The fixture is the one of 3.7: the generated file cases reach the host as requests.
  assert.ok(writes >= 20, `${writes} generated cases mutated the host mount`);
});

test("the calibration set holds the shapes of 4.5", () => {
  const cases = calibration();
  assert.equal(cases.filter((c) => c.id.startsWith("cal/one-line/")).length, COMMANDS.length);
  assert.equal(cases.filter((c) => c.id.startsWith("cal/one-byte-lines/")).length, COMMANDS.length);
  assert.equal(cases.length, 2 * COMMANDS.length + 3);
  for (const c of cases) if (c.stdin) assert.equal(Buffer.byteLength(c.stdin, "latin1"), KIB64, c.id);
});
