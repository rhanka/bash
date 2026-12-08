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
// be a ratchet lowering or an authorized raise. The named core wasm is rebuilt
// here (base copy) from PR sources at the base budget's path, so a dummy wasm
// in the PR tree is never used; --named is a test hook CI never passes.
// Raise flow: an owner Track decision authorizes one leaf cap raise plus the
// derived-ancestor recomputation it implies. The raise PR changes only the
// budget (new cap, recomputed ancestors, decision in raiseHistory) and the
// ratchet is suppressed for the raised nodes. A later code PR may fill the
// headroom the merged raise left open on the base (while the ratchet holds,
// slack above 0.5% exists only because a decision raised the cap); growth
// without a backing decision fails even below the cap.
// Threat model (owner decision 07/12): the gate guards against ERRORS, not
// FRAUD; it must reliably catch accidental size growth and rule regressions. A
// PR crafted to tamper with the gate through build hooks (kernel/build.rs,
// kernel/Cargo.toml, .cargo, tools/build.mjs rewriting tmp/ or dist/) is out
// of scope; owner CODEOWNERS review of the protected paths covers it. The gate
// runs the base-copy judges over the PR tree as data but claims no job
// isolation against a hostile build.
// Node built-ins only.
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, realpathSync } from "node:fs";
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

// R4 walks kernel/src including symlinks that stay inside the tree, so sources
// behind an in-tree symlink are counted; a symlink escaping the tree (or a
// broken one) fails closed instead of hiding panic sites.
function walkRs(dir, out = [], rootReal = null, seen = new Set()) {
  const root = rootReal ?? realpathSync(dir);
  seen.add(root);
  for (const n of readdirSync(dir).sort()) {
    const p = join(dir, n);
    const st = lstatSync(p);
    if (st.isSymbolicLink()) {
      const target = realpathSync(p);
      if (target !== root && !target.startsWith(root + "/")) throw new Error(`R4: symlink ${p} escapes the tree; refusing to guess`);
      if (seen.has(target)) continue;
      seen.add(target);
      if (lstatSync(target).isDirectory()) walkRs(target, out, root, seen);
      else if (p.endsWith(".rs")) out.push(target);
    } else if (st.isDirectory()) {
      const rp = realpathSync(p);
      if (seen.has(rp)) continue;
      seen.add(rp);
      walkRs(p, out, root, seen);
    } else if (p.endsWith(".rs")) {
      const rp = realpathSync(p);
      if (seen.has(rp)) continue;
      seen.add(rp);
      out.push(p);
    }
  }
  return out;
}

export function countPanicSites(srcDir) {
  let total = 0;
  for (const f of walkRs(srcDir)) total += (readFileSync(f, "utf8").match(PANIC_RE) ?? []).length;
  return total;
}

// R6 counts functions above rules.r6.maxBytes, excluding the listed exceptions.
export function ruleCounts(namedWasmBuf, { maxBytes = 6000, exceptions = [] } = {}) {
  if (!Number.isInteger(maxBytes) || maxBytes < 0) throw new Error(`rules.r6.maxBytes must be a finite non-negative integer, got ${maxBytes}`);
  const ex = new Set(exceptions ?? []);
  const w = parseWasm(namedWasmBuf);
  if (!w.hasNameSection) throw new Error("named core has no name section; rebuild it with -C strip=none");
  const groups = new Map();
  let r3 = 0, r5 = 0, r6 = 0, r10 = 0;
  for (const f of w.functions) {
    if (/core::fmt|format_args/.test(f.name)) r3++;
    if (/dec2flt|flt2dec/.test(f.name)) r5++;
    const bare = f.name.replace(/::h[0-9a-f]{16}$/, "");
    if (f.bodySize > maxBytes && !ex.has(f.name) && !ex.has(bare) && !ex.has(f.rawName ?? "")) r6++;
    if (f.name.includes("drop_in_place")) r10++;
    if (f.bodySize > 64) {
      const k = genericKey(f.name);
      groups.set(k, (groups.get(k) ?? 0) + 1);
    }
  }
  return { r1: [...groups.values()].filter((n) => n > 4).length, r3, r5, r6, r10 };
}

// Every rule ceiling (and rules.r6.maxBytes) must be a finite non-negative
// integer; anything else fails closed because NaN comparisons would silently
// disable the rule gates.
export function validateCeilings(budget) {
  const problems = [];
  for (const [k, v] of Object.entries(budget.rules ?? {})) {
    if (k === "note") continue;
    if (!v || typeof v !== "object" || Array.isArray(v)) { problems.push(`rules.${k} must be an object, got ${JSON.stringify(v)}`); continue; }
    if (!Number.isInteger(v?.ceiling) || v.ceiling < 0) problems.push(`rules.${k}.ceiling must be a finite non-negative integer, got ${JSON.stringify(v?.ceiling)}`);
    if (v && "maxBytes" in v && (!Number.isInteger(v.maxBytes) || v.maxBytes < 0)) problems.push(`rules.${k}.maxBytes must be a finite non-negative integer, got ${JSON.stringify(v.maxBytes)}`);
    if (v && "exceptions" in v && !Array.isArray(v.exceptions)) problems.push(`rules.${k}.exceptions must be an array`);
  }
  return problems;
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
    return vs.length >= 3 ? vs.reduce((s, v) => s + v, 0) / vs.length : null;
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
      if (merged.has(n)) { if (!built) sub += merged.get(n); continue; }
      const cls = classOf(budget, n);
      const counted = Math.max(share, cls && means[cls] != null ? means[cls] : share);
      sub += counted;
      names.push({ name: n, family: f.id, class: cls, counted: Math.round(counted) });
    }
    famProj += sub;
  }
  const total = Math.round((m.get("js-graph")?.gz ?? 0) + (m.get("core")?.gz ?? 0) + famProj + (m.get("reserve")?.gz ?? 0));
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
  let created = null, dossier = null, creatorBy = null;
  let selected = null, selectedRaise = null, lastOutcome = null, selActorOk = false, outActorOk = false;
  const isOwner = (e) => creatorBy !== null && e.by === creatorBy && e.prov?.proposed !== true;
  for (const e of events) {
    if (!e || e.aggregate !== "decision" || e.aggregateId !== decisionId) continue;
    if (e.type === "decision.created" && e.payload?.accountable === "owner" && e.payload?.sizeRaise) {
      created = e.payload.sizeRaise;
      dossier = e.payload?.dossier ?? null;
      creatorBy = typeof e.by === "string" && e.by.startsWith("human:") ? e.by : null;
    }
    if (e.type === "decision.option-selected" && typeof e.payload?.optionId === "string") {
      selected = e.payload.optionId;
      selectedRaise = e.payload?.sizeRaise ?? null;
      selActorOk = isOwner(e);
    }
    if (e.type === "decision.outcome") {
      lastOutcome = e.payload?.to;
      outActorOk = isOwner(e);
    }
  }
  if (!created || !selected || lastOutcome !== "go" || !selActorOk || !outActorOk) return null;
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
    try { events.push(JSON.parse(line)); } catch { return null; }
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

const capOf = (b, id) => [...(b.nodes ?? []).map((n) => [n.id, n.cap]), ...(b.families ?? []).map((f) => [f.id, f.cap]), ["families", b.familiesNode?.cap]].find(([k]) => k === id)?.[1];

// A derived-ancestor cap change that exactly recomputes from its components'
// caps is implied by the leaf change under it; one owner decision for the leaf
// authorizes the recomputation too, so the ancestor needs no record of its own.
export function impliedDerivedIds(budget, base) {
  if (!base) return new Set();
  const ids = new Set();
  for (const n of (base.nodes ?? []).filter((n) => n.derived)) {
    const pr = budget.nodes?.find((x) => x.id === n.id);
    const bSum = n.derived.reduce((s, id) => s + (capOf(base, id) ?? NaN), 0);
    const pSum = (pr?.derived ?? []).reduce((s, id) => s + (capOf(budget, id) ?? NaN), 0);
    if (capOf(budget, n.id) !== capOf(base, n.id) && capOf(budget, n.id) === pSum && capOf(base, n.id) === bSum) ids.add(n.id);
  }
  if (base.familiesNode) {
    const bSum = (base.families ?? []).reduce((s, f) => s + f.cap, 0);
    const pSum = (budget.families ?? []).reduce((s, f) => s + f.cap, 0);
    if (capOf(budget, "families") !== capOf(base, "families") && capOf(budget, "families") === pSum && capOf(base, "families") === bSum) ids.add("families");
  }
  return ids;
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
  const inBaseHistory = new Set(base?.raiseHistory ?? []);
  const claimed = (budget.raise ?? []).some((r) => !inBaseHistory.has(r.decision));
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
  const problems = [], authorized = [];
  const raised = raisedCaps(budget, base);
  const implied = impliedDerivedIds(budget, base);
  const baseHist = new Set(base.raiseHistory ?? []);
  for (const rec of (budget.raise ?? [])) {
    // A record whose decision is already in the base raise history is residue
    // of a merged raise: it must not fail later PRs. Single-use is enforced
    // below when the cap actually moves again.
    if (baseHist.has(rec.decision)) continue;
    if (!raised.some((r) => r.id === rec.node && r.oldCap === rec.oldCap && r.newCap === rec.newCap)) {
      problems.push({ fail: `${rec.node}: raise record ${rec.decision} matches no cap increase; a record authorizes one node change only` });
    }
  }
  for (const r of raised) {
    if (implied.has(r.id)) { authorized.push(r.id); continue; }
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

// Budget structure pinned against the base (B2): namedBuild, projectionEnforced,
// raiseHistory, merged entries, every cap and all structure must be present and
// unchanged unless an authorized raise covers the exact cap increase; removing
// a node always fails. An authorized node stays pinned except for that cap.
// Lowering the reserve or an unbuilt family cap always fails. A ratchet
// lowering of a built node and the derived-ancestor recomputation it implies
// (or a leaf raise implies) are allowed. An unbuilt family gaining files
// (shipping) is planned progress and needs no raise, but the names stay
// pinned and the shipped files must not reuse another node's files.
export function checkStructure(budget, base, authorized = []) {
  if (!base) return [];
  const problems = [];
  const auth = (id) => authorized.includes(id);
  const implied = impliedDerivedIds(budget, base);
  const seenIds = new Set();
  for (const [kind, list] of [["node", budget.nodes ?? []], ["family", budget.families ?? []]]) {
    for (const x of list) {
      if (seenIds.has(x.id)) problems.push({ fail: `${kind} ${x.id} duplicated; ids are unique` });
      else seenIds.add(x.id);
    }
  }
  if (budget.familiesNode && seenIds.has(budget.familiesNode.id ?? "families")) problems.push({ fail: `node ${budget.familiesNode.id ?? "families"} duplicated; ids are unique` });
  if (budget.namedBuild?.namedCore !== base.namedBuild?.namedCore) problems.push({ fail: `namedBuild.namedCore changed ${base.namedBuild?.namedCore} -> ${budget.namedBuild?.namedCore}; the named build path comes from the base budget` });
  if ((budget.namedBuild?.namedCoreBuild ?? "") !== (base.namedBuild?.namedCoreBuild ?? "")) problems.push({ fail: `namedBuild.namedCoreBuild changed; the named build recipe comes from the base budget` });
  if ((budget.projectionEnforced ?? false) !== (base.projectionEnforced ?? false)) problems.push({ fail: `projectionEnforced changed ${base.projectionEnforced ?? false} -> ${budget.projectionEnforced ?? false} without an authorized raise` });
  const baseHist = base.raiseHistory ?? [], prHist = budget.raiseHistory ?? [];
  if (!baseHist.every((d, i) => prHist[i] === d)) problems.push({ fail: `raiseHistory cleared or reordered; appended decisions only` });
  if (!prHist.every((d) => baseHist.includes(d) || (budget.raise ?? []).some((r) => r.decision === d))) problems.push({ fail: `raiseHistory names a decision with no raise record` });
  for (const k of Object.keys(base.targets ?? {})) {
    if (!(k in (budget.targets ?? {}))) problems.push({ fail: `target ${k} removed; removing a node fails` });
    else if (budget.targets[k] !== base.targets[k]) problems.push({ fail: `target ${k} changed ${base.targets[k]} -> ${budget.targets[k]} without an authorized raise` });
  }
  const capChange = (id, oldCap, newCap, { reserve = false, unbuilt = false } = {}) => {
    if (newCap === oldCap) return;
    if (auth(id) && newCap > oldCap) return;
    if (implied.has(id)) return;
    if (newCap < oldCap) {
      if (reserve || unbuilt) problems.push({ fail: `${id}: cap lowering ${oldCap} -> ${newCap} needs a decision; reserve and unbuilt caps never shrink silently` });
      return;
    }
    problems.push({ fail: `${id}: cap raised ${oldCap} -> ${newCap} B without an authorized raise` });
  };
  for (const n of base.nodes) {
    const c = budget.nodes.find((x) => x.id === n.id);
    if (!c) { problems.push({ fail: `node ${n.id} removed; removing a node fails` }); continue; }
    if (!sameList(c.files, n.files) || !sameList(c.derived, n.derived)) problems.push({ fail: `node ${n.id} structure changed; an authorized raise covers only the exact cap` });
    if ((c.unbuilt ?? false) !== (n.unbuilt ?? false)) problems.push({ fail: `node ${n.id} unbuilt changed; the unbuilt flag is pinned` });
    capChange(n.id, n.cap, c.cap, { reserve: n.id === "reserve", unbuilt: Boolean(n.unbuilt) });
  }
  for (const n of budget.nodes) {
    if (!base.nodes.some((x) => x.id === n.id)) problems.push({ fail: `node ${n.id} added without an authorized raise` });
  }
  if (!budget.familiesNode) problems.push({ fail: `familiesNode removed; removing a node fails` });
  else capChange("families", base.familiesNode.cap, budget.familiesNode.cap);
  // claimedFiles counts every claim, nodes and families alike: a file owned
  // twice would be measured twice, once per owner cap. Shipped family files
  // must live under dist/.
  const claimedFiles = new Map();
  for (const n of budget.nodes ?? []) for (const x of (n.files ?? [])) claimedFiles.set(x, (claimedFiles.get(x) ?? 0) + 1);
  for (const f of budget.families ?? []) for (const x of (f.files ?? [])) claimedFiles.set(x, (claimedFiles.get(x) ?? 0) + 1);
  for (const f of budget.families ?? []) for (const x of (f.files ?? [])) {
    if (!String(x).startsWith("dist/")) problems.push({ fail: `family ${f.id} file ${x} is not under dist/; family artefacts ship in dist/` });
  }
  for (const f of base.families) {
    const c = budget.families.find((x) => x.id === f.id);
    if (!c) { problems.push({ fail: `family ${f.id} removed; removing a node fails` }); continue; }
    const baseBuilt = (f.files ?? []).length > 0 && !f.unbuilt;
    const ships = !baseBuilt && (c.files ?? []).length > 0;
    if ((!baseBuilt && !ships && !sameList(c.files, f.files)) || (baseBuilt && !sameList(c.files, f.files)) || (ships && c.unbuilt)) {
      problems.push({ fail: `family ${f.id} files changed; shipping clears unbuilt and keeps names pinned` });
    }
    if (!ships && (c.unbuilt ?? false) !== (f.unbuilt ?? false)) problems.push({ fail: `family ${f.id} unbuilt changed; the unbuilt flag is pinned (shipping clears it once)` });
    if (ships && (c.files ?? []).some((x) => (claimedFiles.get(x) ?? 0) > 1)) problems.push({ fail: `family ${f.id} shipped against a file already counted elsewhere` });
    if (baseBuilt && ((c.files ?? []).length === 0 || c.unbuilt)) problems.push({ fail: `family ${f.id} was shipped and lost its files; unlisting a shipped file evades every cap` });
    if (!sameList(c.names, f.names)) problems.push({ fail: `family ${f.id} names changed; an authorized raise covers only the exact cap` });
    if (JSON.stringify(c.merged ?? []) !== JSON.stringify(f.merged ?? []) && !auth(f.id) && !ships) problems.push({ fail: `family ${f.id} merged entries changed without an authorized raise` });
    if (ships) for (const e of (c.merged ?? [])) {
      if (!e || typeof e.name !== "string" || !Number.isInteger(e.gz) || e.gz <= 0) {
        problems.push({ fail: `family ${f.id} merged entry must carry a positive integer gz; shipping must not inject zero or negative bytes into the projection` });
        break;
      }
    }
    // The first PR that ships a family lowers its cap to measured plus the
    // ratchet headroom (SZ §8.2): exempt ships from the unbuilt lowering ban.
    capChange(f.id, f.cap, c.cap, { unbuilt: Boolean(f.unbuilt) && !ships });
  }
  for (const f of budget.families) {
    if (!base.families.some((x) => x.id === f.id)) problems.push({ fail: `family ${f.id} added without an authorized raise` });
  }
  for (const k of Object.keys(base.rules ?? {})) {
    if (!(k in (budget.rules ?? {}))) { problems.push({ fail: `rule ${k} removed; removing a node fails` }); continue; }
    const o = base.rules[k].ceiling, n2 = budget.rules[k].ceiling;
    if (n2 !== o) {
      if (!(auth(`rules.${k}`) && n2 > o) && !(typeof n2 === "number" && n2 < o)) problems.push({ fail: `rule ${k} ceiling changed ${o} -> ${n2} without an authorized raise` });
    }
    if (base.rules[k].maxBytes !== undefined && budget.rules[k].maxBytes !== base.rules[k].maxBytes) problems.push({ fail: `rule ${k} maxBytes changed; the R6 threshold comes from the base budget` });
    if (base.rules[k].exceptions !== undefined && !sameList(budget.rules[k].exceptions, base.rules[k].exceptions)) problems.push({ fail: `rule ${k} exceptions changed; the R6 exception list comes from the base budget` });
  }
  for (const k of Object.keys(budget.rules ?? {})) {
    if (!(k in (base.rules ?? {}))) problems.push({ fail: `rule ${k} added without an authorized raise` });
  }
  for (const k of Object.keys(base.classes ?? {})) {
    if (k === "note") continue;
    if (!budget.classes?.[k]) { problems.push({ fail: `projection class ${k} removed; removing a node fails` }); continue; }
    if (!sameList(budget.classes[k].members, base.classes[k].members)) problems.push({ fail: `projection class ${k} members changed; an authorized raise covers only the exact cap` });
  }
  return problems;
}

// No growth against the base CI build on the same runner (B1/B5): the CI job
// builds the base and the PR on one runner and compares them. Any increase
// over the base bytes fails without a backing Track decision, even under the
// cap; filling headroom a merged raise left open on the base is allowed.
// A base row that is missing fails closed; unbuilt/na rows are skipped.
export function compareBase(measured, baseRoot, budget, base, authorized = []) {
  if (!base) return { problems: [], noticed: true };
  const ref = { ...base, rules: budget.rules };
  const baseRows = new Map(evalBudget(ref, baseRoot).rows.map((r) => [r.id, r]));
  const caps = budgetCaps(budget);
  const problems = [];
  let skipped = 0;
  for (const r of measured.rows) {
    if (r.status !== "ok" && r.status !== "breach") continue;
    const b = baseRows.get(r.id);
    if (!b || (b.status !== "ok" && b.status !== "breach")) {
      if (b?.status === "missing") {
        problems.push({ fail: `${r.id}: base build is missing ${b.missingFile ?? "an artefact"}; the base build failed and the gate refuses to guess` });
      } else { skipped++; }
      continue;
    }
    const cap = caps.get(r.id);
    // No growth (§8.2): any increase over the base CI build fails, even under
    // the cap, unless a Track decision backs it: this PR's authorized raise,
    // or a merged raise whose headroom is still open on the base (while the
    // ratchet holds, slack above 0.5% exists only because a decision raised
    // the cap). The 0.5% slack below the cap is not a license to grow.
    const openHeadroom = typeof cap === "number" && b.gz < cap * 0.995 && r.gz <= cap;
    if (r.gz > b.gz && !authorized.includes(r.id) && !openHeadroom) {
      problems.push({ fail: `${r.id}: ${r.gz} B gz exceeds the base CI build ${b.gz} B (no growth, §8.2; needs a raise)` });
    }
  }
  return { problems, skipped };
}

// Ratchet (§8.2: a PR more than 0.5% under a cap lowers it in the same PR).
// Slack that already existed on the base (headroom a merged raise left open)
// does not force immediate filling: only slack the PR itself creates, or
// widens by shrinking further, is due. noRatchet carries the current raise.
export function ratchetFails(measured, baseRows, noRatchet = new Set()) {
  const out = [];
  const prRows = new Map(measured.rows.map((r) => [r.id, r]));
  for (const r of measured.ratchets) {
    const id = String(r).split(":")[0];
    if (noRatchet.has(id)) continue;
    const pr = prRows.get(id);
    const b = baseRows?.get(id);
    if (pr && b && b.gz < (pr.cap ?? Infinity) * 0.995 && pr.gz >= b.gz) continue;
    out.push(`ratchet due: ${r}`);
  }
  return out;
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

// The base recipe wins over ambient RUSTFLAGS (later rustc flags override
// earlier ones), but ambient flags are never discarded.
export function namedCoreFlags(root, ambient = process.env.RUSTFLAGS) {
  const base = `-C link-self-contained=no -C link-arg=--no-entry -C link-arg=--skip-wit-component --remap-path-prefix=${root}=. -C strip=none`;
  return (ambient ? ambient + " " : "") + base;
}

// Rebuilds the named core from PR sources with the base recipe (base copy),
// so the measured wasm is never a file left in the PR tree. Ambient RUSTFLAGS
// are kept, but the base recipe wins. Fails closed when cargo cannot build it.
export function buildNamedCore(root, baseBudget) {
  const relCore = baseBudget?.namedBuild?.namedCore ?? "tmp/size-named/kernel.core.wasm";
  const namedPath = join(root, relCore);
  mkdirSync(dirname(namedPath), { recursive: true });
  const targetDir = join(root, "tmp/size-target");
  mkdirSync(targetDir, { recursive: true });
  const r = spawnSync("cargo", ["build", "--release", "--locked", "--offline", "--target", "wasm32-wasip2", "-p", "sentropic-bash-kernel"], {
    cwd: root, encoding: "utf8", timeout: 600000,
    env: { ...process.env, LC_ALL: "C", TZ: "UTC", RUSTFLAGS: namedCoreFlags(root), CARGO_TARGET_DIR: targetDir, CARGO_ENCODED_RUSTFLAGS: undefined },
  });
  if (r.error || r.status !== 0) throw new Error(`named core build failed: ${r.error?.message ?? (r.stderr ?? "").slice(0, 500)}`);
  copyFileSync(join(targetDir, "wasm32-wasip2/release/sentropic_bash_kernel.wasm"), namedPath);
  return namedPath;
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
  const namedArg = opt("--named", null);
  let namedPath = namedArg;
  if (!namedPath) {
    try { namedPath = buildNamedCore(root, base ?? budget); }
    catch (e) { fail(`named core: ${e.message}`); }
  }
  const measured = evalBudget(budget, root);
  const fails = [...measured.failures];
  for (const f of validateCeilings(budget)) fails.push(`ceilings: ${f}`);
  // Rule gates on the named build (§7 counts; strict end values arrive later).
  let rules = null;
  try {
    rules = ruleCounts(readFileSync(namedPath), { maxBytes: budget.rules?.r6?.maxBytes, exceptions: budget.rules?.r6?.exceptions });
  } catch (e) {
    fails.push(`rules: cannot read the named core ${namedPath}: ${e.message}; build it with: make size`);
  }
  if (rules) {
    for (const [k, v] of Object.entries(rules)) {
      if (v > budget.rules[k].ceiling) fails.push(`rules.${k}: ${v} exceeds ceiling ${budget.rules[k].ceiling}`);
    }
  }
  let panicSites = null;
  try { panicSites = countPanicSites(join(root, "kernel", "src")); }
  catch (e) { fails.push(`rules.r4: ${e.message}`); }
  if (panicSites !== null && panicSites > budget.rules.r4.ceiling) fails.push(`rules.r4: ${panicSites} panic sites exceed ceiling ${budget.rules.r4.ceiling}`);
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
  const noRatchet = new Set([...authorized, ...impliedDerivedIds(budget, base)]);
  let grew = true;
  while (grew) {
    grew = false;
    for (const n of (budget.nodes ?? []).filter((n) => n.derived)) {
      if (!noRatchet.has(n.id) && (n.derived ?? []).some((k) => noRatchet.has(k))) { noRatchet.add(n.id); grew = true; }
    }
    if ((budget.families ?? []).some((f) => noRatchet.has(f.id))) {
      if (!noRatchet.has("families")) { noRatchet.add("families"); grew = true; }
    }
  }
  const baseRows = base ? new Map(evalBudget({ ...base, rules: budget.rules }, baseDir).rows.map((r) => [r.id, r])) : null;
  for (const msg of ratchetFails(measured, baseRows, noRatchet)) fails.push(msg);
  for (const p of checkStructure(budget, base, authorized)) fails.push(`structure: ${p.fail}`);
  const cmp = compareBase(measured, opt("--base-root"), budget, base, authorized);
  for (const p of (cmp.problems ?? [])) fails.push(`base: ${p.fail}`);
  if (cmp.skipped) console.log(`note: no-growth check skipped for ${cmp.skipped} row(s) without a base build (CI builds both)`);
  const proj = projection(budget, measured);
  if (budget.projectionEnforced && proj.status === "fail") fails.push(`projection: ${proj.total} B exceeds ${proj.target} B at parity`);
  console.log(formatTable(budget, measured, proj));
  console.log(`panic sites (R4): ${panicSites ?? "n/a"} / ${budget.rules.r4.ceiling}`);
  if (rules) console.log(`named core rules: ${Object.entries(rules).map(([k, v]) => `${k}=${v}/${budget.rules[k].ceiling}`).join(" ")}`);
  if (fails.length > 0) {
    for (const f of fails) console.log(`FAIL ${f}`);
    process.exit(1);
  }
  console.log("size gate: OK");
}
