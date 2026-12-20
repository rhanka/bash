// Differential S8a tests: analyzeSites, trace and coverage between shipped and candidate (--features bc2).
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { Instance } from "../host/core/instance.js";
import { analyzeSites } from "../host/core/analysis.js";
import { dec, enc, internal } from "./kt.mjs";

const load = (p) => new WebAssembly.Module(readFileSync(p));
const shippedMod = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candMod = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const makeInst = (m) => { const i = new Instance(m, internal()); i.engine.configure(256n << 20n); return i; };
const lims = { maxLiveBytes: 64 << 20, maxHeredocSize: 16384 };

function walkCases(dir) {
  const out = [];
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const p = join(dir, e.name);
    if (e.isDirectory()) out.push(...walkCases(p));
    else if (e.name.endsWith(".case.json")) out.push(p);
  }
  return out.sort();
}
function runExec(engine, script) {
  let fiber;
  try {
    const vfs = engine.Vfs.create(4_000_000n);
    const shell = engine.Shell.create(vfs, {
      limits: { profile: "contain", overrides: [] }, grants: {},
      customCommands: [], env: [], defaultLayout: false, trace: true, coverage: true,
    });
    fiber = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false });
    let step = fiber.run((1n << 64n) - 1n);
    for (let i = 0; i < 5000 && step.tag !== "done"; i++) {
      if (step.tag === "out-of-fuel") { step = fiber.run((1n << 64n) - 1n); continue; }
      break;
    }
    if (step.tag !== "done") return { done: false };
    return {
      done: true, exit: step.val.exitCode, out: dec(fiber.takeStdout(65536)), err: dec(fiber.takeStderr(65536)),
      trace: fiber.takeTrace(1024), cov: Array.from(fiber.takeCoverage(4096)),
    };
  } catch { return { done: false }; } finally { try { fiber?.[Symbol.dispose](); } catch {} }
}

const LA1 = [
  "# é\n  printf '%s' \"a b\" '' | grep -n a", "pwd '", "é".repeat(8193), "",
  "if pwd; then cat 'a b'; else \"$C\" x; fi", "printf '%s' \"$(mcp_read 'x')\"",
  "(( $(pwd) + 1 ))", "[[ a =~ \"$(cat)\" ]]", "printf @($(pwd)|a)",
  "#" + "é".repeat(8191) + "x", "#" + "é".repeat(8192), "#" + "x".repeat(2048),
  "pwd > \"$(cat)\"", "p'rint'f \"%s\" '$(pwd); *'; pwd", "pwd() { cat; }; pwd", "eval pwd",
  "{ ".repeat(64) + "pwd;" + " };".repeat(64), "{ ".repeat(65) + "pwd;" + " };".repeat(65),
  "pwd;".repeat(128), "pwd;".repeat(129), "cat" + " x".repeat(63), "cat" + " x".repeat(64),
  `cat '${"é".repeat(512)}'`, `cat '${"é".repeat(512)}x'`, `pwd > '${"x".repeat(1024)}'`, `pwd > '${"x".repeat(1025)}'`,
  "(( a[\"$($C)\"] ))", "(( a[\"$($C)\"]=1 ))", "(( a[\"key\"] ))",
  "{ ".repeat(63) + "printf @(a); " + "}; ".repeat(63), "{ ".repeat(64) + "printf @(a); " + "}; ".repeat(64),
  "{ ".repeat(62) + "printf @(@(a)); " + "}; ".repeat(62), "{ ".repeat(63) + "printf @(@(a)); " + "}; ".repeat(63),
  "{ ".repeat(61) + "printf @(@(\"a\")); " + "}; ".repeat(61), "{ ".repeat(62) + "printf @(@(\"a\")); " + "}; ".repeat(62),
  "{ ".repeat(62) + "printf $(printf @(a)); " + "}; ".repeat(62), "{ ".repeat(63) + "printf $(printf @(a)); " + "}; ".repeat(63),
  "python3.12 -c pass", "timeout 1 pwd", "./script", "pwd; pwd() { echo x; }",
  "printf \"%s\" \"${x:-$(pwd)}\"", "cat <<< \"$(pwd)\"", "case x in \"$(pwd)\") pwd;; esac",
  "for x in \"$(pwd)\"; do pwd; done", "select x in \"$(pwd)\"; do pwd; done", "select x in \"$(pwd)\"; do pwd; done > out",
  "coproc cat <<< \"$(pwd)\"", "coproc JOB { cat <<< \"$(pwd)\"; }", "coproc JOB (cat <<< \"$(pwd)\")",
  "coproc JOB if true; then pwd; fi > out", "coproc JOB select x in \"$(pwd)\"; do pwd; done > out", "coproc JOB (( 1 + $(pwd) ))",
  "printf \"`pwd`\" \"`cat \\$X`\"", "A=($(pwd)); printf '%s' \"$(mcp_read 'x')\" '$(ignored)' \"${A:-$(ls)}\" > >(cat)",
  "printf x > '../scratch//a/../note'", "printf x > /scratch/dir/file", "printf x > /scratch-sibling/dir/file",
  "printf x 2> /scratch/a", "printf x >> /scratch/a", "printf x > /scratch/a > /scratch/b",
  "printf x > \"$target\"", "printf '%s' \"$VAR\"", "printf \"$FMT\" value", "! ! pwd", "printf $\"x\"",
];

test("S8a analyzeSites matches shipped on LA1 cases and limits", () => {
  const is = makeInst(shippedMod), ic = candMod ? makeInst(candMod) : null;
  for (const s of LA1) { const a = analyzeSites(is, lims, s, 100000); if (ic) assert.deepEqual(analyzeSites(ic, lims, s, 100000), a, s); }
  for (const [lim, ok] of [[1, false], [2, true]]) assert.equal(analyzeSites(ic ?? is, { maxLiveBytes: 64 << 20, maxHeredocSize: lim }, "cat <<EOF\nx\nEOF\n", 100000).complete, ok);
  assert.equal(analyzeSites(ic ?? is, lims, "#" + "x".repeat(2048), 1).reason, "limit");
});

if (candMod) test("S8a full corpus analyzeSites, trace and coverage comparison", () => {
  const is = makeInst(shippedMod), ic = makeInst(candMod);
  const ns = is.engine.coverageFeatures(), nc = ic.engine.coverageFeatures();
  let total = 0, anaDiff = 0, traceDiff = 0, covDiff = 0, execMatch = 0;
  for (const f of walkCases("test/cases")) {
    const c = JSON.parse(readFileSync(f, "utf8")), noFiles = !(c.files && Object.keys(c.files).length > 0);
    for (const s of c.steps ?? []) {
      if (typeof s.script !== "string") continue;
      total++;
      if (JSON.stringify(analyzeSites(is, lims, s.script, 100000)) !== JSON.stringify(analyzeSites(ic, lims, s.script, 100000))) anaDiff++;
      if (noFiles && s.script.length <= 2048) {
        const es = runExec(is.engine, s.script), ec = runExec(ic.engine, s.script);
        if (!es.done || !ec.done || (ec.exit === 2 && ec.err === "sh2: unsupported\n")) continue;
        if (es.exit !== ec.exit || es.out !== ec.out || es.err !== ec.err) continue;
        execMatch++;
        if (JSON.stringify(es.trace) !== JSON.stringify(ec.trace)) traceDiff++;
        if (JSON.stringify(es.cov.map((i) => ns[i])) !== JSON.stringify(ec.cov.map((i) => nc[i]))) covDiff++;
      }
    }
  }
  assert.equal(traceDiff, 0, "expected zero trace diffs");
  assert.ok(total >= 9000 && execMatch >= 3500);
  assert.ok(anaDiff <= 78, `analyzeSites diffs exceeded pin: ${anaDiff}/${total}`);
  assert.ok(covDiff <= 28, `coverage diffs exceeded pre-existing baseline: ${covDiff}/${execMatch}`);
});
