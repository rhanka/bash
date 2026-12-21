// Differential SH8 tests: malformed function-keyword inputs, exact work-meter parity,
// and admission work-boundary sweeps between shipped and candidate (--features bc2).
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { instantiate } from "../dist/js/kernel/kernel.js";
import { Instance } from "../host/core/instance.js";
import { analyzeSites } from "../host/core/analysis.js";
import { admitAgentScript } from "../host/core/agent.js";

const load = (p) => new WebAssembly.Module(readFileSync(p));
const shippedMod = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candMod = process.env.SZBC2_CORE ? load(process.env.SZBC2_CORE) : null;
const makeInst = (m) => {
  const i = new Instance(m, { kernel: { instantiate, module: m } });
  i.engine.configure(256n << 20n);
  return i;
};
const lims = { maxLiveBytes: 64 << 20, maxHeredocSize: 16384 };

const MALFORMED_FN = [
  "! function f() ; pwd",
  "! function f() | pwd",
  "! function f() & pwd",
  "! function f() && pwd",
  "time function f() ; pwd",
  "A=1 ! function f() ; pwd",
  "A=1 function&& { pwd; } ; pwd",
  "A=1 function& { pwd; } ; pwd",
  "A=1 function| { pwd; } ; pwd",
  "A=1 function|| { pwd; } ; pwd",
  "! function|| { pwd; } ; pwd",
  "A=1 function ; { pwd; } ; pwd",
];

function walkCases(dir) {
  const out = [];
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const p = join(dir, e.name);
    if (e.isDirectory()) out.push(...walkCases(p));
    else if (e.name.endsWith(".case.json")) out.push(p);
  }
  return out.sort();
}

function admitOutcome(inst, script, workLimit) {
  const bytes = new TextEncoder().encode(script).length;
  let left = workLimit;
  const charge = (n) => (left -= n) >= 0;
  if (!charge(Math.ceil(bytes / 32))) return undefined;
  const remaining = left;
  const analysisWork = Math.min(100_000, remaining);
  const meter = { work: 0 };
  const report = analyzeSites(inst, lims, script, analysisWork, meter);
  if (report === undefined) return analysisWork < remaining ? "shape" : undefined;
  if (!charge(meter.work)) return undefined;
  const admitted = admitAgentScript(report, charge);
  return typeof admitted === "string" ? admitted : [...admitted].sort();
}

test("SH8 malformed function-keyword rows match shipped report, work and admission", () => {
  const is = makeInst(shippedMod);
  const ic = candMod ? makeInst(candMod) : null;
  for (const s of MALFORMED_FN) {
    const ms = { work: 0 };
    const rs = analyzeSites(is, lims, s, 100_000, ms);
    assert.equal(rs.reason, "syntax", s);
    assert.equal(rs.sites.length, 0, s);
    if (!ic) continue;
    const mc = { work: 0 };
    const rc = analyzeSites(ic, lims, s, 100_000, mc);
    assert.deepEqual(rc, rs, `report:${s}`);
    assert.ok(mc.work > 0 && mc.work <= ms.work, `work:${s}: ${mc.work} vs ${ms.work}`);
    for (const lim of [Math.max(0, mc.work - 1), mc.work, mc.work + 1]) {
      const mca = { work: 0 };
      const b = analyzeSites(ic, lims, s, lim, mca);
      if (lim < mc.work) assert.equal(b, undefined, `lim=${lim}:${s}`);
      else { assert.deepEqual(b, rs, `lim=${lim}:${s}`); assert.equal(mca.work, mc.work, `limwork=${lim}:${s}`); }
    }
    for (let w = ms.work + 10; w <= 200; w++) {
      assert.deepEqual(admitOutcome(ic, s, w), admitOutcome(is, s, w), `admit w=${w}:${s}`);
    }
  }
});

if (candMod) test("SH8 full corpus has zero analyzeSites diff and bounded linear work vs shipped", () => {
  const is = makeInst(shippedMod);
  const ic = makeInst(candMod);
  let total = 0, nonSynGt = 0;
  for (const f of walkCases("test/cases")) {
    const c = JSON.parse(readFileSync(f, "utf8"));
    for (const st of c.steps ?? []) {
      if (typeof st.script !== "string") continue;
      total++;
      const ms = { work: 0 }, mc = { work: 0 };
      const rs = analyzeSites(is, lims, st.script, 100_000, ms);
      const rc = analyzeSites(ic, lims, st.script, 100_000, mc);
      assert.deepEqual(rc, rs, `report:${f}:${st.script}`);
      if (rs.reason !== "syntax" && mc.work > ms.work) nonSynGt++;
      assert.ok(mc.work <= ms.work + 5, `work:${f}:${st.script}: ${mc.work} vs ${ms.work}`);
    }
  }
  assert.equal(nonSynGt, 0, `nonSynGt=${nonSynGt}`);
  assert.ok(total >= 9000, `total=${total}`);
});
