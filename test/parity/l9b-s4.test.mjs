// L9b S4 parity replay: strict cases diff empty; Group D cases 11-12 are
// excluded here under the local P-L9b-9 row (errata E2: exclusions.json is
// conductor-owned) and proved directly below (spec 2.4 item 5, gate 2):
// every step runs in order on the case files and cwd, with exact stdout,
// stderr and exitCode per step and the exact final fs under the cwd.
// Divergent step indices: case 11 step 0; case 12 steps 0-3 (every step,
// so no step is left to snapshot equality). Expected values are the
// proposed GNU row of 5.19, never the divergent snapshot fields.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "../../host/index.js";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const S4_EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences, "P-L9b-9": "upstream-defect" },
  cases: {
    "l9b-s4/11-tee-dash": "P-L9b-9",
    "l9b-s4/12-tee-write-errors": "P-L9b-9",
    ...baseExclusions.cases,
  },
};

defineParityTests({
  adapter,
  casesDir: path("../cases/l9b-s4"),
  snapshotsDir: path("../cases/l9b-s4"),
  exclusions: S4_EXCLUSIONS,
  reportPath: path("../../tmp/parity-report-l9b-s4.json"),
});

function decodeContent(v) {
  return typeof v === "string" ? Buffer.from(v) : Buffer.from(v.base64, "base64");
}

function decodeFiles(files) {
  const out = {};
  for (const [k, v] of Object.entries(files ?? {})) {
    out[k] = typeof v === "object" && v !== null && "content" in v
      ? { ...v, content: decodeContent(v.content) }
      : typeof v === "string" ? v : Buffer.from(v.base64, "base64");
  }
  return out;
}

async function readTree(bash, cwd) {
  const out = {};
  for (const p of bash.fs.getAllPaths()) {
    if (p !== cwd && !p.startsWith(`${cwd}/`)) continue;
    const st = await bash.fs.lstat(p);
    if (st.isFile) out[p] = { kind: "file", mode: st.mode, content: { base64: Buffer.from(await bash.fs.readFileBuffer(p)).toString("base64") } };
    else if (st.isDirectory) out[p] = { kind: "directory", mode: st.mode };
    else if (st.isSymbolicLink) out[p] = { kind: "symlink", target: await bash.fs.readlink(p) };
  }
  return out;
}

function expectedTree(obj, extra) {
  const cwd = obj.cwd ?? "/home/user";
  const out = { [cwd]: { kind: "directory", mode: 493 } };
  const addDirs = (p) => {
    let d = p;
    while (d !== cwd && d.startsWith(`${cwd}/`)) {
      d = d.slice(0, d.lastIndexOf("/"));
      out[d] = { kind: "directory", mode: 493 };
    }
  };
  for (const [p, v] of Object.entries(obj.files ?? {})) {
    addDirs(p);
    const hasMode = typeof v === "object" && v !== null && !("base64" in v);
    const content = hasMode ? decodeContent(v.content) : decodeContent(v);
    out[p] = { kind: "file", mode: hasMode ? (v.mode ?? 420) : 420, content: { base64: content.toString("base64") } };
  }
  for (const [p, text] of Object.entries(extra)) {
    addDirs(p);
    out[p] = { kind: "file", mode: 420, content: { base64: Buffer.from(text).toString("base64") } };
  }
  return out;
}

async function runCaseDirect(caseFile, expectedSteps, wantFlags, extraFiles) {
  const obj = JSON.parse(readFileSync(path(`../cases/l9b-s4/${caseFile}`), "utf8"));
  const flags = [];
  const bash = new Bash({
    executionLimitProfile: "normal",
    ...(obj.engine?.executionLimits ? { executionLimits: obj.engine.executionLimits } : {}),
    cwd: obj.cwd ?? "/home/user",
    files: decodeFiles(obj.files),
    coverage: { hit: (f) => { if (f.startsWith("cmd:flag:")) flags.push(f); } },
  });
  for (let i = 0; i < obj.steps.length; i++) {
    const step = obj.steps[i];
    const r = await bash.exec(step.script, step.stdin !== undefined ? { stdin: step.stdin } : {});
    const [out, err = "", code = 0] = expectedSteps[i];
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, err, code], `${obj.id} step ${i}: ${step.script}`);
  }
  assert.deepEqual(flags, wantFlags, `${obj.id} coverage`);
  assert.deepEqual(await readTree(bash, obj.cwd ?? "/home/user"), expectedTree(obj, extraFiles), `${obj.id} final fs`);
}

test("l9b-s4/11-tee-dash (P-L9b-9, divergent step 0)", () => runCaseDirect("11-tee-dash.case.json", [
  ["V\nV\n[0]\n"],
], [], {}));

test("l9b-s4/12-tee-write-errors (P-L9b-9, divergent steps 0-3)", () => runCaseDirect("12-tee-write-errors.case.json", [
  ["hi\n[1]\n", "tee: cannot write 'no/dir/f.txt': No such file or directory\n"],
  ["hi\n[1]\n", "tee: cannot write 'd': Is a directory\n"],
  ["hi\n[1]\n", "tee: cannot write 'no/dir/f.txt': No such file or directory\n"],
  ["hi\n[1]\n", "tee: cannot write 'no/dir/f.txt': No such file or directory\n"],
], ["cmd:flag:tee:-a"], { "/home/user/good.txt": "hi\n" }));
