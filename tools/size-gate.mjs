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
import { spawnSync } from "node:child_process";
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
  // name left on an allocated share AND no name left unclassified; fail:
  // above target; else unproven. An unclassified name is never pass (B4):
  // without a class it has neither a share-table row nor a class mean.
  const unclassified = names.filter((n) => !n.class).length;
  const proven = unclassified === 0 && Object.keys(means).every((c) => perClass[c].samples >= 3 || perClass[c].unmerged === 0);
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

// Raise decisions resolve through the base branch Track store (SZ §8.2).
// Preferred path: the read-only `track` CLI (`track decision show <id>
// --json`, syntax per `track --help`) when it is on PATH. Fallback: the base
// .track/events.jsonl parsed read-only, only when the CLI is absent. The
// record carries `via: "cli" | "file"` so the caller logs which path resolved
// it. Either path must show: a decision.created with accountable owner
// carrying an exact sizeRaise {node, oldCap, newCap}, a
// decision.option-selected whose option approves that exact raise (the
// selected dossier option or the selection event itself carries the same
// sizeRaise), and a decision.outcome to go. Anything else — including a
// commit-message substring, a missing selection, or a selection approving a
// different option — does not resolve.
// The CLI runs in the BASE checkout (cwd = parent of the base .track), never the
// PR tree, so a PR cannot authorize its own raise by appending to its .track.
export function defaultRunCli(decisionId, baseDir) {
  if (!baseDir) return null;
  try {
    const r = spawnSync("track", ["decision", "show", decisionId, "--json"], { cwd: baseDir, encoding: "utf8", timeout: 15000 });
    if (r.error || r.status !== 0 || !r.stdout.trim()) return null;
    return r.stdout;
  } catch { return null; }
}

const withVia = (r, via) => (r ? { ...r, via } : null);

function decideFromEvents(events, decisionId) {
  let created = null, dossier = null, selected = null, selectedRaise;
  let outcomeGo = false;
  for (const e of events) {
    if (!e || e.aggregate !== "decision" || e.aggregateId !== decisionId) continue;
    if (e.type === "decision.created" && e.payload?.accountable === "owner" && e.payload?.sizeRaise) {
      created = e.payload.sizeRaise;
      dossier = e.payload?.dossier ?? null;
    }
    if (e.type === "decision.option-selected" && typeof e.payload?.optionId === "string") {
      selected = e.payload.optionId;
      if (e.payload?.sizeRaise) selectedRaise = e.payload.sizeRaise;
    }
    if (e.type === "decision.outcome" && e.payload?.to === "go") outcomeGo = true;
  }
  if (!created || !selected || !outcomeGo) return null;
  const { node, oldCap, newCap } = created;
  if (typeof node !== "string" || typeof oldCap !== "number" || typeof newCap !== "number") return null;
  const same = (r) => r && r.node === node && r.oldCap === oldCap && r.newCap === newCap;
  const opts = dossier?.options;
  if (Array.isArray(opts) && opts.length > 0) {
    const opt = opts.find((o) => o?.id === selected);
    if (!opt || !same(opt.sizeRaise ?? selectedRaise)) return null;
  } else if (!same(selectedRaise)) {
    return null;
  }
  return { node, oldCap, newCap };
}

export function resolveRaiseDecision(trackDir, decisionId, { runCli = defaultRunCli } = {}) {
  const cliOut = runCli(decisionId, dirname(trackDir));
  if (cliOut != null) {
    let parsed = null;
    try {
      const j = JSON.parse(cliOut);
      parsed = Array.isArray(j) ? j : Array.isArray(j?.events) ? j.events : null;
    } catch { parsed = null; }
    if (!parsed) return null; // CLI present but unreadable: fail closed, no file fallback
    return withVia(decideFromEvents(parsed, decisionId), "cli");
  }
  let text;
  try { text = readFileSync(join(trackDir, "events.jsonl"), "utf8"); } catch { return null; }
  const events = [];
  for (const line of text.split("\n")) {
    if (!line.trim()) continue;
    try { events.push(JSON.parse(line)); } catch { continue; }
  }
  return withVia(decideFromEvents(events, decisionId), "file");
}

export function budgetCaps(b) {
  return new Map([...b.nodes.map((n) => [n.id, n.cap]), ...b.families.map((f) => [f.id, f.cap]), ["families", b.familiesNode.cap], ...Object.entries(b.rules).map(([k, v]) => [`rules.${k}`, v.ceiling])]);
}

export function raisedCaps(budget, base) {
  if (!base) return [];
  const before = budgetCaps(base);
  const raised = [];
  for (const [id, cap] of budgetCaps(budget)) {
    if ((before.get(id) ?? cap) < cap) raised.push({ id, oldCap: before.get(id), newCap: cap });
  }
  return raised;
}

// The raise-PR scope rule (B3): a PR that raises a cap may change only
// size-budget.json, plus BRANCH.md and the Track reference (.track/). Any
// other changed file fails. changedFiles lists repo-relative paths; when it
// is unknown (not an array) and a raise exists, the gate fails closed.
export const RAISE_SCOPE_ALLOW = Object.freeze(["size-budget.json", "BRANCH.md"]);
const inRaiseScope = (f) => {
  const p = String(f).replace(/^\.\//, "");
  return RAISE_SCOPE_ALLOW.includes(p) || p === ".track" || p.startsWith(".track/");
};

export function checkRaiseScope(budget, base, changedFiles) {
  const claimed = (budget.raise ?? []).length > 0;
  const raised = raisedCaps(budget, base);
  if (!claimed && raised.length === 0) return [];
  if (!Array.isArray(changedFiles)) return [{ fail: `raise: cannot verify the raise-PR scope (changed files unknown); run in a git checkout or pass --changed` }];
  const bad = changedFiles.filter((f) => !inRaiseScope(f));
  if (bad.length > 0) return [{ fail: `raise: the PR raises a cap but also changes ${bad.join(", ")}; a raise PR may change only size-budget.json, BRANCH.md and the Track reference (.track/)` }];
  return [];
}

// Read-only discovery of PR-changed files for the raise scope rule: the base
// worktree HEAD diffed against the PR HEAD, plus untracked PR files. Returns
// null when git cannot tell (non-git roots); the scope rule then fails closed
// only when a raise exists.
export function discoverChangedFiles(baseRoot, prRoot) {
  try {
    const b = spawnSync("git", ["-C", baseRoot, "rev-parse", "HEAD"], { encoding: "utf8" });
    if (b.status !== 0 || !b.stdout.trim()) return null;
    const d = spawnSync("git", ["-C", prRoot, "diff", "--name-only", b.stdout.trim(), "HEAD", "--"], { encoding: "utf8" });
    if (d.status !== 0) return null;
    const u = spawnSync("git", ["-C", prRoot, "ls-files", "--others", "--exclude-standard"], { encoding: "utf8" });
    return `${d.stdout}\n${u.status === 0 ? u.stdout : ""}`.split("\n").map((s) => s.trim()).filter(Boolean);
  } catch { return null; }
}

export function checkRaise(budget, base, resolve) {
  if (!base) return { problems: [{ notice: "G-0 bootstrap: no base size-budget.json; initial caps recorded by SZ-0a" }], authorized: [] };
  const before = budgetCaps(base);
  const problems = [], authorized = [];
  const raised = raisedCaps(budget, base);
  for (const rec of (budget.raise ?? [])) {
    if (!raised.some((r) => r.id === rec.node && r.oldCap === rec.oldCap && r.newCap === rec.newCap)) {
      problems.push({ fail: `${rec.node}: raise record ${rec.decision} matches no cap increase; a record authorizes one node change only` });
    }
  }
  for (const r of raised) {
    const recs = (budget.raise ?? []).filter((x) => x.node === r.id);
    const rec = recs.find((x) => x.oldCap === r.oldCap && x.newCap === r.newCap);
    if (!rec) { problems.push({ fail: `${r.id}: cap raised ${r.oldCap} -> ${r.newCap} B without an exact raise record` }); continue; }
    if (recs.length > 1 || (budget.raise ?? []).filter((x) => x.decision === rec.decision).length > 1) { problems.push({ fail: `${r.id}: decision ${rec.decision} authorizes one node change only` }); continue; }
    if ((base.raiseHistory ?? []).includes(rec.decision)) { problems.push({ fail: `${r.id}: decision ${rec.decision} is already in the raise history` }); continue; }
    if (!(budget.raiseHistory ?? []).includes(rec.decision)) { problems.push({ fail: `${r.id}: decision ${rec.decision} must be appended to raiseHistory in the same PR` }); continue; }
    const d = resolve(rec.decision);
    if (!d || d.node !== r.id || d.oldCap !== r.oldCap || d.newCap !== r.newCap) { problems.push({ fail: `${r.id}: decision ${rec.decision} does not resolve to a base owner decision naming ${r.id} ${r.oldCap} -> ${r.newCap} B` }); continue; }
    authorized.push(r.id);
  }
  return { problems, authorized };
}

// The §2 cap-sum identity (B5): the targets are owner constants, every
// derived cap must equal the sum of its components' caps, and the families
// aggregate must equal the sum of the family caps. Raw caps must add up too
// wherever the derived node and every component carry one.
export function checkIdentity(budget) {
  const problems = [];
  if (budget.targets?.pTotal !== IDENTITY.pTotal) problems.push({ fail: `targets.pTotal is ${budget.targets?.pTotal}; §2 fixes it at ${IDENTITY.pTotal}` });
  if (budget.targets?.pCold !== IDENTITY.pCold) problems.push({ fail: `targets.pCold is ${budget.targets?.pCold}; §2 fixes it at ${IDENTITY.pCold}` });
  const caps = new Map([
    ...((budget.nodes ?? []).map((n) => [n.id, n.cap])),
    ...((budget.families ?? []).map((f) => [f.id, f.cap])),
  ]);
  if (budget.familiesNode) caps.set(budget.familiesNode.id ?? "families", budget.familiesNode.cap);
  const rawCaps = new Map([
    ...((budget.nodes ?? []).filter((n) => typeof n.rawCap === "number").map((n) => [n.id, n.rawCap])),
    ...((budget.families ?? []).filter((f) => typeof f.rawCap === "number").map((f) => [f.id, f.rawCap])),
  ]);
  if (budget.familiesNode && typeof budget.familiesNode.rawCap === "number") rawCaps.set(budget.familiesNode.id ?? "families", budget.familiesNode.rawCap);
  for (const n of (budget.nodes ?? []).filter((n) => n.derived)) {
    const parts = (n.derived ?? []).map((id) => caps.get(id));
    if (parts.some((v) => typeof v !== "number")) {
      problems.push({ fail: `${n.id}: unknown component in derived list; the budget structure is corrupt` });
      continue;
    }
    const sum = parts.reduce((s, v) => s + v, 0);
    if (n.cap !== sum) problems.push({ fail: `${n.id}: cap ${n.cap} B does not equal the sum of its components (${(n.derived ?? []).join(" + ")}) = ${sum} B (B5 cap-sum identity)` });
    if (typeof n.rawCap === "number") {
      const rawParts = (n.derived ?? []).map((id) => rawCaps.get(id));
      if (rawParts.every((v) => typeof v === "number") && n.rawCap !== rawParts.reduce((s, v) => s + v, 0)) {
        problems.push({ fail: `${n.id}: rawCap ${n.rawCap} B does not equal the sum of its components' rawCaps = ${rawParts.reduce((s, v) => s + v, 0)} B (B5 cap-sum identity)` });
      }
    }
  }
  if (budget.familiesNode && Array.isArray(budget.families)) {
    const sum = budget.families.reduce((s, f) => s + f.cap, 0);
    if (budget.familiesNode.cap !== sum) problems.push({ fail: `families: cap ${budget.familiesNode.cap} B does not equal the sum of the family caps = ${sum} B (B5 cap-sum identity)` });
  }
  return problems;
}

const sameList = (a, b) => JSON.stringify([...(a ?? [])].sort()) === JSON.stringify([...(b ?? [])].sort());

// Budget structure pinned against the base (B2): every node, family, target
// and familiesNode must be present and unchanged unless a valid raise
// authorizes the change; removing a node always fails. An unbuilt family
// gaining files (shipping) is planned progress and needs no raise.
export function checkStructure(budget, base, authorized = []) {
  if (!base) return [];
  const problems = [];
  const auth = (id) => authorized.includes(id);
  for (const k of Object.keys(base.targets ?? {})) {
    if (!(k in (budget.targets ?? {}))) problems.push({ fail: `target ${k} removed; removing a node fails` });
    else if (budget.targets[k] !== base.targets[k] && !auth(`targets.${k}`)) problems.push({ fail: `target ${k} changed ${base.targets[k]} -> ${budget.targets[k]} without an authorized raise` });
  }
  for (const n of base.nodes) {
    const c = budget.nodes.find((x) => x.id === n.id);
    if (!c) { problems.push({ fail: `node ${n.id} removed; removing a node fails` }); continue; }
    if (!sameList(c.files, n.files) || !sameList(c.derived, n.derived)) {
      if (!auth(n.id)) problems.push({ fail: `node ${n.id} structure changed without an authorized raise` });
    }
  }
  for (const n of budget.nodes) {
    if (!base.nodes.some((x) => x.id === n.id)) problems.push({ fail: `node ${n.id} added without an authorized raise` });
  }
  if (!budget.familiesNode) problems.push({ fail: `familiesNode removed; removing a node fails` });
  for (const f of base.families) {
    const c = budget.families.find((x) => x.id === f.id);
    if (!c) { problems.push({ fail: `family ${f.id} removed; removing a node fails` }); continue; }
    const baseBuilt = (f.files ?? []).length > 0 && !f.unbuilt;
    const ships = !baseBuilt && (c.files ?? []).length > 0;
    if ((!baseBuilt && !ships && !sameList(c.files, f.files)) || (baseBuilt && !sameList(c.files, f.files))) {
      if (!auth(f.id)) problems.push({ fail: `family ${f.id} files changed without an authorized raise` });
    }
    if (baseBuilt && ((c.files ?? []).length === 0 || c.unbuilt)) problems.push({ fail: `family ${f.id} was shipped and lost its files; unlisting a shipped file evades every cap` });
    if (!sameList(c.names, f.names) && !auth(f.id)) problems.push({ fail: `family ${f.id} names changed without an authorized raise` });
  }
  for (const f of budget.families) {
    if (!base.families.some((x) => x.id === f.id)) problems.push({ fail: `family ${f.id} added without an authorized raise` });
  }
  for (const k of Object.keys(base.rules ?? {})) {
    if (!(k in (budget.rules ?? {}))) problems.push({ fail: `rule ${k} removed; removing a node fails` });
  }
  for (const k of Object.keys(budget.rules ?? {})) {
    if (!(k in (base.rules ?? {}))) problems.push({ fail: `rule ${k} added without an authorized raise` });
  }
  for (const k of Object.keys(base.classes ?? {})) {
    if (k === "note") continue;
    if (!budget.classes?.[k]) { problems.push({ fail: `projection class ${k} removed; removing a node fails` }); continue; }
    if (!sameList(budget.classes[k].members, base.classes[k].members) && !auth(`class.${k}`)) {
      problems.push({ fail: `projection class ${k} members changed without an authorized raise` });
    }
  }
  return problems;
}

// No growth against the base CI build on the same runner (B1/B5): the CI job
// builds the base and the PR on one runner and compares them. Rows the base
// build does not produce are skipped with a notice; anything else that grows
// needs an authorized raise.
export function compareBase(measured, baseRoot, budget, base, authorized = []) {
  if (!base) return { problems: [], noticed: true };
  const ref = { ...base, rules: budget.rules };
  const baseRows = new Map(evalBudget(ref, baseRoot).rows.map((r) => [r.id, r]));
  const problems = [];
  let skipped = 0;
  for (const r of measured.rows) {
    if (r.status !== "ok" && r.status !== "breach") continue;
    const b = baseRows.get(r.id);
    if (!b || (b.status !== "ok" && b.status !== "breach")) { skipped++; continue; }
    if (r.gz > b.gz && !authorized.includes(r.id)) {
      problems.push({ fail: `${r.id}: ${r.gz} B gz exceeds the base CI build ${b.gz} B (no growth, §8.2; needs a raise)` });
    }
  }
  return { problems, skipped };
}

export function formatTable(budget, measured, proj) {
  const lines = ["node | raw | gzip-9 | cap | ratio to just-bash (353,000 B) | status"];
  for (const r of measured.rows) {
    const ratio = r.gz ? (r.gz / JB_RATIO_BASE).toFixed(2) + "x" : "-";
    lines.push(`${r.id} | ${r.raw} | ${r.gz ?? "-"} | ${r.cap} | ${ratio} | ${r.status}`);
  }
  lines.push(`projection P_total at parity | - | ${proj.total} | ${proj.target} | ${(proj.total / JB_RATIO_BASE).toFixed(2)}x | ${proj.status}${budget.projectionEnforced ? "" : " (reported only before G2)"}`);
  const still = (proj.names ?? []).map((n) => `${n.name}(${n.family}/${n.class}, ${n.counted}B)`).join(", ");
  lines.push(`still on allocated shares (${(proj.names ?? []).length}): ${still || "-"}`);
  return lines.join("\n");
}

const argv = process.argv.slice(2);
const opt = (name, dflt) => {
  const i = argv.indexOf(name);
  return i >= 0 ? argv[i + 1] : dflt;
};
const has = (name) => argv.includes(name);

if (argv[0] === "--help") {
  console.log("usage: node tools/size-gate.mjs --base-root dir [--pr-root dir] [--budget path] [--named path] [--changed a,b] [--allow-g0-bootstrap]");
  process.exit(0);
}

if (process.argv[1] && import.meta.url === (await import("node:url")).pathToFileURL(process.argv[1]).href) {
  const fail = (msg) => { console.log(`FAIL ${msg}`); process.exit(1); };
  let judges;
  try {
    judges = loadBaseJudges(opt("--base-root", null), { bootstrap: has("--allow-g0-bootstrap") });
  } catch (e) { fail(e.message); }
  console.log(`judges from: ${judges.from}`);
  const root = resolve(opt("--pr-root", opt("--root", ROOT)));
  const budget = loadBudget(opt("--budget", join(root, "size-budget.json")));
  const base = judges.baseBudget;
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
  for (const p of checkIdentity(budget)) fails.push(`identity: ${p.fail}`);
  // Raise, structure and no-growth rules against the base (§8.1-§8.2).
  const baseDir = resolve(opt("--base-root"));
  const vias = new Set();
  const resolveDecision = (id) => {
    const r = resolveRaiseDecision(join(baseDir, ".track"), id);
    if (r) vias.add(r.via);
    return r;
  };
  if ((budget.raise ?? []).length > 0 && !existsSync(join(baseDir, ".track", "events.jsonl"))) {
    fails.push(`raise: raises claimed but the base Track store is unreadable; failing closed`);
  }
  const changedArg = opt("--changed", null);
  const changedFiles = changedArg ? changedArg.split(",").map((s) => s.trim()).filter(Boolean) : discoverChangedFiles(baseDir, root);
  if ((budget.raise ?? []).length > 0) {
    console.log(`note: raise-PR scope checked against ${changedArg ? "--changed" : changedFiles ? "git diff" : "an unknown file list"}`);
  }
  for (const p of checkRaiseScope(budget, base, changedFiles)) fails.push(p.fail);
  const { problems: raiseProblems, authorized } = checkRaise(budget, base, resolveDecision);
  if ((budget.raise ?? []).length > 0) {
    console.log(`note: raise decisions resolved via ${vias.size > 0 ? [...vias].join(", ") : "no resolved decision"} (track CLI when on PATH, else the base .track events)`);
  }
  for (const p of raiseProblems) {
    if (p.fail) fails.push(`raise: ${p.fail}`);
    else console.log(`note: ${p.notice}`);
  }
  for (const p of checkStructure(budget, base, authorized)) fails.push(`structure: ${p.fail}`);
  const cmp = compareBase(measured, opt("--base-root"), budget, base, authorized);
  for (const p of (cmp.problems ?? [])) fails.push(`base: ${p.fail}`);
  if (cmp.skipped) console.log(`note: no-growth check skipped for ${cmp.skipped} row(s) without a base build (CI builds both)`);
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
