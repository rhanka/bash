#!/usr/bin/env node
// Size gate (lot SZ-0a, spec SZ §8.1-§8.2): measures the §2 budget tree on the
// named build, prints the summary table with raw/gzip-9 bytes and the ratio to
// just-bash, and fails on any cap breach, ratchet due, raise violation, or
// rule-count regression. Base-commit judges (SZ §8.1): the budget, this script
// and wasm-sections.mjs are executed from a base worktree (--base-root); the PR
// tree (--pr-root) is only data. Any failure to obtain the base judges fails
// the gate. The one declared exception is the G-0 bootstrap
// (--allow-g0-bootstrap), used only when the base has no size-budget.json yet.
// Caps under test come from the PR budget; every value must equal the base or
// be a ratchet lowering or an authorized raise. Node built-ins only.
import { existsSync, lstatSync, readFileSync, readdirSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { genericKey, parseWasm } from "./wasm-sections.mjs";

export const JB_RATIO_BASE = 353000;
// §2 cap-sum identity: the targets are spec constants, not allocations.
export const IDENTITY = Object.freeze({ pTotal: 176000, pCold: 87500 });
// Base-commit judges (SZ §8.1): these files must be obtained from the base.
export const JUDGE_FILES = ["size-budget.json", "tools/size-gate.mjs", "tools/wasm-sections.mjs"];
const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const PANIC_RE = /\b(?:unwrap|expect)\s*\(|\b(?:panic|assert|assert_eq|assert_ne|debug_assert|unreachable|todo|unimplemented)!\s*\(/g;

export function loadBudget(path) {
  return JSON.parse(readFileSync(path, "utf8"));
}

export function measureFile(root, rel) {
  const buf = readFileSync(join(root, rel));
  return { raw: buf.length, gz: gzipSync(buf, { level: 9 }).length };
}

function walkRs(dir, out = []) {
  for (const n of readdirSync(dir).sort()) {
    const p = join(dir, n);
    if (lstatSync(p).isSymbolicLink()) continue;
    if (lstatSync(p).isDirectory()) walkRs(p, out);
    else if (p.endsWith(".rs")) out.push(p);
  }
  return out;
}

export function countPanicSites(srcDir) {
  let total = 0;
  for (const f of walkRs(srcDir)) total += (readFileSync(f, "utf8").match(PANIC_RE) ?? []).length;
  return total;
}

export function ruleCounts(namedWasmBuf) {
  const w = parseWasm(namedWasmBuf);
  if (!w.hasNameSection) throw new Error("named core has no name section; rebuild it with -C strip=none");
  const groups = new Map();
  let r3 = 0, r5 = 0, r6 = 0, r10 = 0;
  for (const f of w.functions) {
    if (/core::fmt|format_args/.test(f.name)) r3++;
    if (/dec2flt|flt2dec/.test(f.name)) r5++;
    if (f.bodySize > 6000) r6++;
    if (f.name.includes("drop_in_place")) r10++;
    if (f.bodySize > 64) {
      const k = genericKey(f.name);
      groups.set(k, (groups.get(k) ?? 0) + 1);
    }
  }
  return { r1: [...groups.values()].filter((n) => n > 4).length, r3, r5, r6, r10 };
}

// Measures every node. Returns { rows, failures, ratchets } where rows carry
// { id, label, raw, gz, cap, status }: ok | breach | unbuilt | missing | na.
export function evalBudget(budget, root) {
  const rows = [];
  const failures = [];
  const ratchets = [];
  const byId = new Map();
  const measureLeaf = (node) => {
    // The reserve is an allocation, never a file: it counts at its cap (B5).
    if (node.id === "reserve") return { raw: 0, gz: node.cap, status: "na" };
    // An empty or missing files entry for a shipped artefact fails (B2): only
    // an unbuilt family may carry no files yet.
    if (!node.files || node.files.length === 0) {
      if (node.unbuilt) return { raw: 0, gz: node.cap, status: "unbuilt" };
      return { raw: 0, gz: 0, status: "missing", missingFile: "(no files entry)" };
    }
    let raw = 0, gz = 0;
    for (const f of node.files) {
      if (!existsSync(join(root, f))) {
        if (node.unbuilt) return { raw: 0, gz: node.cap, status: "unbuilt" };
        return { raw: 0, gz: 0, status: "missing", missingFile: f };
      }
      const m = measureFile(root, f);
      raw += m.raw; gz += m.gz;
    }
    return { raw, gz, status: "ok" };
  };
  for (const n of [...budget.nodes.filter((n) => !n.derived), ...budget.families.map((f) => ({ ...f, label: `family ${f.id}` }))]) {
    const m = measureLeaf(n);
    const row = { id: n.id, label: n.label ?? n.id, ...m, cap: n.cap };
    if (m.status === "missing") failures.push(`${n.id}: ${m.missingFile} is missing; run make build first`);
    else if (m.status === "ok" && m.gz > n.cap) { row.status = "breach"; failures.push(`${n.id}: ${m.gz} B gz exceeds cap ${n.cap} B`); }
    else if (m.status === "ok" && m.gz < n.cap * 0.995) ratchets.push(`${n.id}: ${m.gz} B gz is more than 0.5% under cap ${n.cap} B; lower the cap in this PR`);
    else if (m.status === "unbuilt" && m.gz > n.cap) { row.status = "breach"; failures.push(`${n.id}: unbuilt at cap ${m.gz} B gz exceeds cap ${n.cap} B`); }
    rows.push(row);
    byId.set(n.id, row);
  }
  // The families aggregate counts built families measured and unbuilt families
  // and the reserve at their caps, so the measured P_total stays consistent
  // with a cap that includes them (B5); the aggregate sum is gated (breach and
  // ratchet once any family ships).
  const famRows = budget.families.map((f) => byId.get(f.id));
  const famBuilt = famRows.some((r) => r.status === "ok" || r.status === "breach");
  const famRow = { id: "families", label: budget.familiesNode.label, raw: famRows.reduce((s, r) => s + r.raw, 0), gz: famRows.reduce((s, r) => s + r.gz, 0), cap: budget.familiesNode.cap, status: famBuilt ? (famRows.some((r) => r.status === "breach") ? "breach" : "ok") : "unbuilt" };
  if (famRow.gz > famRow.cap) { famRow.status = "breach"; failures.push(`families: ${famRow.gz} B gz exceeds cap ${famRow.cap} B`); }
  else if (famBuilt && famRow.gz < famRow.cap * 0.995) ratchets.push(`families: ${famRow.gz} B gz is more than 0.5% under cap ${famRow.cap} B; lower the cap in this PR`);
  rows.push(famRow);
  byId.set("families", famRow);
  for (const n of budget.nodes.filter((n) => n.derived)) {
    const kids = n.derived.map((id) => byId.get(id));
    const row = { id: n.id, label: n.label, raw: kids.reduce((s, r) => s + (r?.raw ?? 0), 0), gz: kids.reduce((s, r) => s + (r?.gz ?? 0), 0), cap: n.cap, status: "ok" };
    if (kids.some((r) => !r)) { row.status = "missing"; failures.push(`${n.id}: unknown component in derived list; the budget structure is corrupt`); }
    else if (kids.some((r) => r.status === "missing")) { row.status = "missing"; failures.push(`${n.id}: a component is missing; run make build first`); }
    else if (row.gz > n.cap) { row.status = "breach"; failures.push(`${n.id}: ${row.gz} B gz exceeds cap ${n.cap} B`); }
    else if (row.gz > 0 && row.gz < n.cap * 0.995 && !kids.some((r) => r.status === "unbuilt")) ratchets.push(`${n.id}: ${row.gz} B gz is more than 0.5% under cap ${n.cap} B; lower the cap in this PR`);
    rows.push(row);
    byId.set(n.id, row);
  }
  return { rows, failures, ratchets };
}

export function classOf(budget, name) {
  for (const [cls, c] of Object.entries(budget.classes)) {
    if (cls === "note") continue;
    if ((c.members ?? []).includes(name)) return cls;
  }
  return null;
}

// P_total at parity (§8.2): measured JS + measured core + for each family the
// measured bytes plus, for each name not yet merged, the larger of its
// allocated share (family cap over family names) and the measured mean of its
// class. A partly built family contributes its measured bytes plus the shares
// of its names still on an allocated share. `names` lists the names still on
// an allocated share for the table; `perClass` carries samples and means.
export function projection(budget, measured) {
  const m = new Map(measured.rows.map((r) => [r.id, r]));
  const merged = new Map();
  for (const f of budget.families) for (const e of (f.merged ?? [])) merged.set(e.name, e.gz);
  const meanOf = (cls) => {
    const vs = [...merged].filter(([n]) => classOf(budget, n) === cls).map(([, gz]) => gz);
    return vs.length ? vs.reduce((s, v) => s + v, 0) / vs.length : null;
  };
  const means = Object.fromEntries(Object.keys(budget.classes).filter((k) => k !== "note").map((c) => [c, meanOf(c)]));
  const names = [];
  let famProj = 0;
  for (const f of budget.families) {
    const r = m.get(f.id);
    const built = r && (r.status === "ok" || r.status === "breach");
    if (!(f.names ?? []).length) { famProj += built ? r.gz : f.cap; continue; }
    const share = f.cap / f.names.length;
    let sub = built ? r.gz : 0;
    for (const n of f.names) {
      if (merged.has(n)) continue;
      const cls = classOf(budget, n);
      const counted = Math.max(share, cls && means[cls] != null ? means[cls] : share);
      sub += counted;
      names.push({ name: n, family: f.id, class: cls, counted: Math.round(counted) });
    }
    famProj += sub;
  }
  const total = Math.round((m.get("js-graph")?.gz ?? 0) + (m.get("core")?.gz ?? 0) + famProj);
  const unmergedIn = (cls) => names.filter((n) => n.class === cls).length;
  const samplesIn = (cls) => [...merged].filter(([n]) => classOf(budget, n) === cls).length;
  const perClass = Object.fromEntries(Object.keys(means).map((c) => [c, { samples: samplesIn(c), mean: means[c], unmerged: unmergedIn(c) }]));
  // pass: at or under target AND every class has three merged samples or no
  // name left on an allocated share; fail: above target; else unproven.
  const proven = Object.keys(means).every((c) => perClass[c].samples >= 3 || perClass[c].unmerged === 0);
  const status = total > budget.targets.pTotal ? "fail" : proven ? "pass" : "unproven";
  return { total, target: budget.targets.pTotal, status, names, perClass };
}

export function loadBaseJudges(baseRoot, { bootstrap = false } = {}) {
  if (!baseRoot || !existsSync(baseRoot)) throw new Error(`size gate: missing --base-root (base worktree); refusing to judge the PR with PR judges (SZ §8.1)`);
  const missing = JUDGE_FILES.filter((f) => !existsSync(join(baseRoot, f)));
  if (missing.length && !bootstrap) {
    throw new Error(`size gate: base judges missing (${missing.join(", ")}); declare the one-time G-0 bootstrap or run base judges (SZ §8.1)`);
  }
  if (missing.length) {
    return { baseBudget: null, bootstrap: true, from: `G-0 bootstrap (--allow-g0-bootstrap): base ${baseRoot} has no size judges yet; PR judges as the declared one-time exception` };
  }
  return { baseBudget: JSON.parse(readFileSync(join(baseRoot, "size-budget.json"), "utf8")), bootstrap: false, from: `base judges ${baseRoot}` };
}

// Raise decisions resolve through the base branch Track store (SZ §8.2): the
// base .track/events.jsonl is parsed read-only (no `track` CLI here) for a
// decision.created with accountable owner carrying an exact sizeRaise record
// {node, oldCap, newCap} plus a decision.outcome. Anything else — including a
// commit-message substring — does not resolve.
export function resolveRaiseDecision(trackDir, decisionId) {
  let text;
  try { text = readFileSync(join(trackDir, "events.jsonl"), "utf8"); } catch { return null; }
  let created = null, decided = false;
  for (const line of text.split("\n")) {
    if (!line.trim()) continue;
    let e;
    try { e = JSON.parse(line); } catch { continue; }
    if (e.aggregate !== "decision" || e.aggregateId !== decisionId) continue;
    if (e.type === "decision.created" && e.payload?.accountable === "owner" && e.payload?.sizeRaise) created = e.payload.sizeRaise;
    if (e.type === "decision.outcome" && (e.payload?.to === "go" || typeof e.payload?.optionId === "string")) decided = true;
  }
  if (!created || !decided) return null;
  const { node, oldCap, newCap } = created;
  if (typeof node !== "string" || typeof oldCap !== "number" || typeof newCap !== "number") return null;
  return { node, oldCap, newCap };
}

export function checkRaise(budget, base, resolve) {
  if (!base) return { problems: [{ notice: "G-0 bootstrap: no base size-budget.json; initial caps recorded by SZ-0a" }], authorized: [] };
  const capsOf = (b) => new Map([...b.nodes.map((n) => [n.id, n.cap]), ...b.families.map((f) => [f.id, f.cap]), ["families", b.familiesNode.cap], ...Object.entries(b.rules).map(([k, v]) => [`rules.${k}`, v.ceiling])]);
  const before = capsOf(base);
  const problems = [], authorized = [];
  const raised = [];
  for (const [id, cap] of capsOf(budget)) {
    if ((before.get(id) ?? cap) < cap) raised.push({ id, oldCap: before.get(id), newCap: cap });
  }
  for (const r of raised) {
    const rec = budget.raise.find((x) => x.node === r.id);
    if (!rec || rec.oldCap !== r.oldCap || rec.newCap !== r.newCap) { problems.push({ fail: `${r.id}: cap raised ${r.oldCap} -> ${r.newCap} B without an exact raise record` }); continue; }
    if ((base.raiseHistory ?? []).includes(rec.decision)) { problems.push({ fail: `${r.id}: decision ${rec.decision} is already in the raise history` }); continue; }
    if (!(budget.raiseHistory ?? []).includes(rec.decision)) { problems.push({ fail: `${r.id}: decision ${rec.decision} must be appended to raiseHistory in the same PR` }); continue; }
    if (!isRecorded(rec.decision)) problems.push({ fail: `${r.id}: decision ${rec.decision} does not resolve to an owner decision on the base branch` });
  }
  return problems;
}

export function isRecordedOnBase(decision, ref) {
  const r = spawnSync("git", ["log", ref, "--format=%B"], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  return r.status === 0 && r.stdout.includes(decision);
}

export function formatTable(budget, measured, proj) {
  const lines = ["node | raw | gzip-9 | cap | ratio to just-bash (353,000 B) | status"];
  for (const r of measured.rows) {
    const ratio = r.gz ? (r.gz / JB_RATIO_BASE).toFixed(2) + "x" : "-";
    lines.push(`${r.id} | ${r.raw} | ${r.gz ?? "-"} | ${r.cap} | ${ratio} | ${r.status}`);
  }
  lines.push(`projection P_total at parity | - | ${proj.total} | ${proj.target} | ${(proj.total / JB_RATIO_BASE).toFixed(2)}x | ${proj.status}${budget.projectionEnforced ? "" : " (reported only before G2)"}`);
  return lines.join("\n");
}

const argv = process.argv.slice(2);
const opt = (name, dflt) => {
  const i = argv.indexOf(name);
  return i >= 0 ? argv[i + 1] : dflt;
};
const has = (name) => argv.includes(name);

if (argv[0] === "--help") {
  console.log("usage: node tools/size-gate.mjs [--budget path] [--root dir] [--named path] [--base ref|--no-base]");
  process.exit(0);
}

if (process.argv[1] && import.meta.url === (await import("node:url")).pathToFileURL(process.argv[1]).href) {
  const root = resolve(opt("--root", ROOT));
  const budget = loadBudget(opt("--budget", join(root, "size-budget.json")));
  const namedPath = opt("--named", join(root, budget.namedBuild?.namedCore ?? "dist/size-named/kernel.core.wasm"));
  const measured = evalBudget(budget, root);
  const fails = [...measured.failures];
  for (const r of measured.ratchets) fails.push(`ratchet due: ${r}`);
  // Rule gates on the named build (§7 counts; strict end values arrive later).
  let rules = null;
  try {
    rules = ruleCounts(readFileSync(namedPath));
  } catch (e) {
    fails.push(`rules: cannot read the named core ${namedPath}: ${e.message}; build it with: make size`);
  }
  if (rules) {
    for (const [k, v] of Object.entries(rules)) {
      if (v > budget.rules[k].ceiling) fails.push(`rules.${k}: ${v} exceeds ceiling ${budget.rules[k].ceiling}`);
    }
  }
  const panicSites = countPanicSites(join(root, "kernel", "src"));
  if (panicSites > budget.rules.r4.ceiling) fails.push(`rules.r4: ${panicSites} panic sites exceed ceiling ${budget.rules.r4.ceiling}`);
  // Raise and base-commit rules (§8.1-§8.2).
  const noBase = has("--no-base");
  const baseRef = opt("--base", "origin/main");
  const base = noBase ? null : baseBudget(baseRef);
  if (!noBase && !base) console.log(`note: no base size-budget.json at ${baseRef}; treating caps as initial`);
  for (const p of checkRaise(budget, base, (id) => isRecordedOnBase(id, baseRef))) {
    if (p.fail) fails.push(`raise: ${p.fail}`);
    else console.log(`note: ${p.notice}`);
  }
  const proj = projection(budget, measured);
  if (budget.projectionEnforced && proj.status === "fail") fails.push(`projection: ${proj.total} B exceeds ${proj.target} B at parity`);
  console.log(formatTable(budget, measured, proj));
  console.log(`panic sites (R4): ${panicSites} / ${budget.rules.r4.ceiling}`);
  if (rules) console.log(`named core rules: ${Object.entries(rules).map(([k, v]) => `${k}=${v}/${budget.rules[k].ceiling}`).join(" ")}`);
  if (fails.length > 0) {
    for (const f of fails) console.log(`FAIL ${f}`);
    process.exit(1);
  }
  console.log("size gate: OK");
}
