#!/usr/bin/env node
// Size gate (lot SZ-0a, spec SZ §8.1-§8.2): measures the §2 budget tree on the
// named build, prints the summary table with raw/gzip-9 bytes and the ratio to
// just-bash, and fails on any cap breach, ratchet due, raise violation, or
// rule-count regression. Base-commit judges: caps come from size-budget.json and
// a PR can only raise them with a `raise` record (see §8.2). Node built-ins only.
import { existsSync, lstatSync, readFileSync, readdirSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { spawnSync } from "node:child_process";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { genericKey, parseWasm } from "./wasm-sections.mjs";

export const JB_RATIO_BASE = 353000;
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
    if (!node.files || node.files.length === 0) return { raw: 0, gz: 0, status: "na" };
    let raw = 0, gz = 0;
    for (const f of node.files) {
      if (!existsSync(join(root, f))) {
        if (node.unbuilt) return { raw: 0, gz: 0, status: "unbuilt" };
        return { raw: 0, gz: 0, status: "missing" };
      }
      const m = measureFile(root, f);
      raw += m.raw; gz += m.gz;
    }
    return { raw, gz, status: "ok" };
  };
  for (const n of [...budget.nodes.filter((n) => !n.derived), ...budget.families.map((f) => ({ ...f, label: `family ${f.id}` }))]) {
    const m = measureLeaf(n);
    const row = { id: n.id, label: n.label ?? n.id, ...m, cap: n.cap };
    if (m.status === "missing") failures.push(`${n.id}: ${n.files.find((f) => !existsSync(join(root, f)))} is missing; run make build first`);
    else if (m.status === "ok" && m.gz > n.cap) { row.status = "breach"; failures.push(`${n.id}: ${m.gz} B gz exceeds cap ${n.cap} B`); }
    else if (m.status === "ok" && m.gz < n.cap * 0.995) ratchets.push(`${n.id}: ${m.gz} B gz is more than 0.5% under cap ${n.cap} B; lower the cap in this PR`);
    rows.push(row);
    byId.set(n.id, row);
  }
  // The families aggregate exists for the table once family files ship.
  const famRows = budget.families.map((f) => byId.get(f.id));
  const famBuilt = famRows.some((r) => r.status === "ok" || r.status === "breach");
  const famRow = { id: "families", label: budget.familiesNode.label, raw: famRows.reduce((s, r) => s + r.raw, 0), gz: famRows.reduce((s, r) => s + r.gz, 0), cap: budget.familiesNode.cap, status: famBuilt ? (famRows.some((r) => r.status === "breach") ? "breach" : "ok") : "unbuilt" };
  if (famRow.status === "breach") failures.push(`families: ${famRow.gz} B gz exceeds cap ${famRow.cap} B`);
  rows.push(famRow);
  byId.set("families", famRow);
  for (const n of budget.nodes.filter((n) => n.derived)) {
    const kids = n.derived.map((id) => byId.get(id));
    const row = { id: n.id, label: n.label, raw: kids.reduce((s, r) => s + (r?.raw ?? 0), 0), gz: kids.reduce((s, r) => s + (r?.gz ?? 0), 0), cap: n.cap, status: "ok" };
    if (kids.some((r) => !r || r.status === "missing")) { row.status = "missing"; failures.push(`${n.id}: a component is missing; run make build first`); }
    else if (row.gz > n.cap) { row.status = "breach"; failures.push(`${n.id}: ${row.gz} B gz exceeds cap ${n.cap} B`); }
    else if (row.gz > 0 && row.gz < n.cap * 0.995 && !kids.some((r) => r.status === "unbuilt")) ratchets.push(`${n.id}: ${row.gz} B gz is more than 0.5% under cap ${n.cap} B; lower the cap in this PR`);
    rows.push(row);
    byId.set(n.id, row);
  }
  return { rows, failures, ratchets };
}

export function projection(budget, measured) {
  const m = new Map(measured.rows.map((r) => [r.id, r]));
  const famProj = budget.families.map((f) => {
    const r = m.get(f.id);
    return r.status === "ok" || r.status === "breach" ? r.gz : f.cap;
  }).reduce((s, v) => s + v, 0);
  const reserve = budget.nodes.find((n) => n.id === "reserve")?.cap ?? 0;
  const total = (m.get("js-graph")?.gz ?? 0) + (m.get("core")?.gz ?? 0) + famProj + reserve;
  const allBuilt = budget.families.every((f) => ["ok", "breach"].includes(m.get(f.id).status));
  const status = total > budget.targets.pTotal ? "fail" : allBuilt ? "pass" : "unproven";
  return { total, target: budget.targets.pTotal, status };
}

export function baseBudget(ref) {
  const r = spawnSync("git", ["show", `${ref}:size-budget.json`], { encoding: "utf8" });
  if (r.status !== 0) return null;
  return JSON.parse(r.stdout);
}

export function checkRaise(budget, base, isRecorded) {
  const problems = [];
  if (!base) return [{ notice: "no base size-budget.json; initial caps recorded by SZ-0a" }];
  const capsOf = (b) => new Map([...b.nodes.map((n) => [n.id, n.cap]), ...b.families.map((f) => [f.id, f.cap]), ...Object.entries(b.rules).map(([k, v]) => [`rules.${k}`, v.ceiling])]);
  const before = capsOf(base);
  const raised = [];
  for (const [id, cap] of capsOf(budget)) {
    if ((before.get(id) ?? cap) < cap) raised.push({ id, oldCap: before.get(id), newCap: cap });
  }
  for (const r of raised) {
    const rec = budget.raise.find((x) => x.node === r.id);
    if (!rec || rec.oldCap !== r.oldCap || rec.newCap !== r.newCap) { problems.push({ fail: `${r.id}: cap raised ${r.oldCap} -> ${r.newCap} B without an exact raise record` }); continue; }
    if ((base.raiseHistory ?? []).includes(rec.decision)) { problems.push({ fail: `${r.id}: decision ${rec.decision} is already in the raise history` }); continue; }
