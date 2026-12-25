#!/usr/bin/env node
// Size gate (lot SZ-0a, spec SZ §8.1-§8.2): measures the §2 budget tree on the
// named build, prints the summary table with raw/gzip-9 bytes and the ratio to
// just-bash, and fails on any cap breach, raise violation, or rule-count
// regression. Base-commit judges (SZ §8.1): the budget, this script and
// wasm-sections.mjs are executed from a base worktree (--base-root); the PR
// tree (--pr-root) is only data. Any failure to obtain the base judges fails
// the gate. The one declared exception is the G-0 bootstrap
// (--allow-g0-bootstrap), used only when the base has no size-budget.json yet.
// Caps under test come from the PR budget; every value must equal the base or
// be a ratchet lowering or an authorized raise. The named core wasm is rebuilt
// here (base copy) from PR sources at the base budget's path, so a dummy wasm
// in the PR tree is never used; --named and --base-named are test hooks CI never
// passes. The base named core is built only for a fresh rules.<k> raise.
// Simplified model: no growth over base for every budgeted node (PR gz <= base
// gz on the same runner) except a node authorized by a Track decision consumed
// in this same PR; a raise travels with the code that needs it as
// budget.raise = {decision, node, bytes}, checked against the base .track,
// growing the node and every derived ancestor of it by at most bytes and
// raising the cap by exactly bytes, with the decision appended to raiseHistory.
// A raise record whose decision the base raiseHistory already carries is
// consumed: it is reported and ignored, never validated. A PR carries at most
// ONE fresh record (a decision absent from the base history), it must raise a
// node that also grew in the PR (PR gz > base gz, or PR count > base count for a
// rules.<k> ceiling: a raise travels with the code that needs it), and it is the
// only entry a duplicate check sees. The ratchet
// only reports suggested lower caps and never fails. Shipping an unbuilt family
// flips it from unbuilt to built with its cap set to the measured gz exactly
// (the allocation is spent, not kept), where a null base gz counts as a new
// node and the growth it adds to its derived ancestors is allowed without a
// decision within their caps.
// Threat model (owner decision 07/12): the gate guards against ERRORS, not
// FRAUD; it must reliably catch accidental size growth and rule regressions. A
// PR crafted to tamper with the gate through build hooks (kernel/build.rs,
// kernel/Cargo.toml, .cargo, tools/build.mjs rewriting tmp/ or dist/) is out
// of scope; owner CODEOWNERS review of the protected paths covers it. The gate
// runs the base-copy judges over the PR tree as data but claims no job
// isolation against a hostile build.
// Node built-ins only.
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, realpathSync, statSync } from "node:fs";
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

// Every gate input is read through this guard: a FIFO, device or directory is refused before the read
// (a FIFO would block the gate forever, beyond the reach of any exception handler).
export function readRegular(path, encoding) {
  if (!statSync(path).isFile()) throw new Error(`size gate: ${path} is not a regular file`);
  return readFileSync(path, encoding);
}

export function loadBudget(path) {
  return JSON.parse(readRegular(path, "utf8"));
}

export function measureFile(root, rel) {
  // A directory, FIFO or device under a budget path is refused before any read (a FIFO would block).
  if (!lstatSync(join(root, rel)).isFile()) throw new Error(`size gate: ${rel} is not a regular file`);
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
      if (lstatSync(target).isDirectory()) { seen.add(target); walkRs(target, out, root, seen); }
      else if (p.endsWith(".rs")) {
        if (!statSync(target).isFile()) throw new Error(`R4: ${p} is not a regular file; refusing to read it`);
        seen.add(target); out.push(target);
      }
    } else if (st.isDirectory()) {
      const rp = realpathSync(p);
      if (seen.has(rp)) continue;
      seen.add(rp);
      walkRs(p, out, root, seen);
    } else if (p.endsWith(".rs")) {
      if (!st.isFile()) throw new Error(`R4: ${p} is not a regular file; refusing to read it`);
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
  for (const f of walkRs(srcDir)) total += (readRegular(f, "utf8").match(PANIC_RE) ?? []).length;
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
const isPlainObject = (x) => Boolean(x) && typeof x === "object" && !Array.isArray(x);

// Container shapes, checked once before any other judge reads the budget: every later
// function may then dereference these containers without a guard. A wrong shape fails
// with a message instead of a TypeError (the raise list keeps its own normalizeRaise).
const SHAPE = {
  targets: "object", nodes: "array", families: "array", familiesNode: "object",
  classes: "object", rules: "object", raiseHistory: "array?", namedBuild: "object?",
};
const LIST_FIELDS = ["files", "derived", "names"];
export function validateShape(budget, label = "budget") {
  if (!isPlainObject(budget)) return [`${label} must be an object`];
  const problems = [];
  for (const [key, kind] of Object.entries(SHAPE)) {
    const v = budget[key];
    if (kind.endsWith("?") && v === undefined) continue;
    const ok = kind.startsWith("array") ? Array.isArray(v) : isPlainObject(v);
    if (!ok) { problems.push(`${label}.${key} must be ${kind.startsWith("array") ? "an array" : "an object"}, got ${JSON.stringify(v)}`); continue; }
    if (key === "classes") {
      for (const [k, c] of Object.entries(v)) {
        if (k === "note") continue;
        if (!isPlainObject(c) || !Array.isArray(c.members) || c.members.some((m) => typeof m !== "string")) {
          problems.push(`${label}.classes.${k} must be an object with members: an array of strings, got ${JSON.stringify(c)}`);
        }
      }
    }
    if (Array.isArray(v) && key !== "raiseHistory") {
      v.forEach((x, i) => {
        if (!isPlainObject(x)) { problems.push(`${label}.${key}[${i}] must be an object, got ${JSON.stringify(x)}`); return; }
        // The list fields the judges iterate: absent, or an array of strings.
        for (const f of LIST_FIELDS) {
          if (x[f] === undefined) continue;
          if (!Array.isArray(x[f]) || x[f].some((e) => typeof e !== "string")) {
            problems.push(`${label}.${key}[${i}].${f} must be an array of strings, got ${JSON.stringify(x[f])}`);
          }
        }
        // `merged` holds { name, gz } entries; the structure check reports bad entries one by one.
        if (x.merged !== undefined && !Array.isArray(x.merged)) problems.push(`${label}.${key}[${i}].merged must be an array, got ${JSON.stringify(x.merged)}`);
      });
    }
  }
  return problems;
}

export function validateCeilings(budget) {
  const problems = [];
  if (budget.rules !== undefined && !isPlainObject(budget.rules)) return [`rules must be an object, got ${JSON.stringify(budget.rules)}`];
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
  return { rows, failures, ratchets, merged: mergedSamples(budget, rows, root) };
}

// The measured gz behind every merged[] entry the gate can resolve, read at the
// same index from the family's files (merged[i] describes files[i]): an entry
// whose file is measured on disk carries that measurement, so a recorded gz is
// checked against bytes rather than trusted (SZ §8.2); an entry with no
// measured file of its own keeps the recorded value. Rows come from the caller's
// evalBudget, or from `root` when it is given.
export function mergedSamples(budget, rows = null, root = null) {
  const gzOf = new Map(rows ? rows.map((r) => [r.id, r.gz]) : []);
  const out = [];
  for (const f of budget.families ?? []) {
    const files = f.files ?? [];
    const entries = Array.isArray(f.merged) ? f.merged : [];
    entries.forEach((e, i) => {
      if (!e || typeof e !== "object" || Array.isArray(e)) return;
      if (typeof files[i] !== "string") { out.push({ family: f.id, name: e.name, recorded: e.gz, measured: undefined }); return; }
      let measured = gzOf.get(files[i]);
      if (measured === undefined && root !== null && existsSync(join(root, files[i]))) measured = measureFile(root, files[i]).gz;
      out.push({ family: f.id, name: e.name, recorded: e.gz, measured });
    });
  }
  return out;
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
// of its names still on an allocated share. A merged[] entry whose bytes the
// gate measured counts at its MEASURED gz, not the gz the PR recorded: a
// recorded sample that differs from measured bytes may never move a class mean.
// `names` lists the names still on an allocated share for the table;
// `perClass` carries samples and means.
export function projection(budget, measured) {
  const m = new Map(measured.rows.map((r) => [r.id, r]));
  const merged = new Map();
  for (const e of (measured.merged ?? mergedSamples(budget))) {
    if (!e || typeof e !== "object") continue;
    merged.set(e.name, Number.isInteger(e.measured) ? e.measured : e.recorded);
  }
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
  const baseBudget = JSON.parse(readRegular(join(baseRoot, "size-budget.json"), "utf8"));
  // Only the declared bootstrap above runs without base judges: a base budget that parses to anything
  // but an object (null included) would skip every base comparison.
  if (!baseBudget || typeof baseBudget !== "object" || Array.isArray(baseBudget)) {
    throw new Error(`size gate: base budget ${join(baseRoot, "size-budget.json")} is not a JSON object; refusing to judge without base judges (SZ §8.1)`);
  }
  return { baseBudget, bootstrap: false, from: `base judges ${baseRoot}` };
}

// Raise decisions resolve through the base branch Track store (SZ §8.2).
// Preferred path: the read-only `track` CLI (`track decision show <id>
// --json`, syntax per `track --help`) when it is on PATH. Fallback: the base
// .track/events.jsonl parsed read-only, only when the CLI is absent. The
// record carries `via: "cli" | "file"` so the caller logs which path resolved
// it. Either path must show: exactly one decision.created, by a human with
// accountable owner; exactly one decision.option-selected; and a last
// decision.outcome to go, both by that same human and none of them a proposal.
// The exact sizeRaise {node, bytes} (SZ §8.2 record shape) comes from the
// selected dossier option, which must carry it (`track decision new` writes it
// only there); without dossier options, both the decision root and the
// selection event must carry it. Every copy present on the root, the selected
// option and the selection event must be well formed and agree. Anything else —
// including a commit-message substring, a missing or repeated selection, a
// revised dossier, or a selected option without a raise — does not resolve.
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

const isSizeRaise = (r) => r !== null && typeof r === "object" && !Array.isArray(r) &&
  typeof r.node === "string" && r.node.length > 0 &&
  Number.isInteger(r.bytes) && r.bytes > 0;

function decideFromEvents(events, decisionId) {
  let created = null, selected = null, lastOutcome = null, selActorOk = false, outActorOk = false;
  const isOwner = (e) => created !== null && e.by === created.by && e.prov?.proposed !== true;
  for (const e of events) {
    if (!e || e.aggregate !== "decision" || e.aggregateId !== decisionId) continue;
    if (e.type === "decision.created") {
      // A second creation never resets or replaces the first one.
      if (created || e.payload?.accountable !== "owner" || e.prov?.proposed === true) return null;
      if (typeof e.by !== "string" || !e.by.startsWith("human:")) return null;
      created = e;
    }
    // A revision replaces the options read below, so the original raise is stale.
    if (e.type === "dossier.revised") return null;
    if (e.type === "decision.option-selected") {
      if (selected || typeof e.payload?.optionId !== "string") return null;
      selected = e.payload;
      selActorOk = isOwner(e);
    }
    if (e.type === "decision.outcome") {
      lastOutcome = e.payload?.to;
      outActorOk = isOwner(e);
    }
  }
  if (!created || !selected || lastOutcome !== "go" || !selActorOk || !outActorOk) return null;
  const root = created.payload.sizeRaise, opts = created.payload.dossier?.options;
  // Every place that must carry the raise, then every other copy that is present.
  const copies = [];
  if (Array.isArray(opts) && opts.length > 0) {
    if (new Set(opts.map((o) => o?.id)).size !== opts.length) return null; // ambiguous option ids
    copies.push(opts.find((o) => o?.id === selected.optionId)?.sizeRaise);
    if (root !== undefined) copies.push(root);
    if (selected.sizeRaise !== undefined) copies.push(selected.sizeRaise);
  } else {
    copies.push(root, selected.sizeRaise);
  }
  const [raise] = copies;
  if (!copies.every((r) => isSizeRaise(r) && r.node === raise.node && r.bytes === raise.bytes)) return null;
  return { node: raise.node, bytes: raise.bytes };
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
  try { text = readRegular(join(trackDir, "events.jsonl"), "utf8"); } catch { return null; }
  const events = [];
  for (const line of text.split("\n")) {
    if (!line.trim()) continue;
    try { events.push(JSON.parse(line)); } catch { return null; }
  }
  return withVia(decideFromEvents(events, decisionId), "file");
}

export function budgetCaps(b) {
  return new Map([...b.nodes.map((n) => [n.id, n.cap]), ...b.families.map((f) => [f.id, f.cap]), ["families", b.familiesNode.cap], ...Object.entries(b.rules ?? {}).map(([k, v]) => [`rules.${k}`, v?.ceiling])]);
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

// A raise entry is `{decision: string, node: string, bytes: positive integer}`.
// Anything else (null, a number, a boolean, a string, an array, a missing or
// wrong-typed field) is a shape problem, reported by checkRaise as a clean
// failure rather than a crash.
const isRaiseRecord = (r) => isSizeRaise(r) && typeof r.decision === "string" && r.decision.length > 0;

// budget.raise is normalized ONCE, here, into the list every later function
// consumes: a single record or an array of them, each entry either a validated
// record ({decision, node, bytes}) or a shape problem ({bad, shape}). A scalar
// in any position is a bad entry, never a silent no-op; a non-string scalar as
// the whole value is a bad entry too (a bare `raise: "D1"` names no node).
// `problems` is [] exactly when every entry in `list` is a record.
export function normalizeRaise(budget) {
  const v = budget?.raise;
  const items = Array.isArray(v) ? v : v == null ? [] : [v];
  const list = [], problems = [];
  for (const it of items) {
    if (isRaiseRecord(it)) { list.push({ decision: it.decision, node: it.node, bytes: it.bytes }); continue; }
    const shape = JSON.stringify(it) ?? String(it);
    list.push({ bad: true, shape });
    problems.push({ fail: `raise record must be an object carrying a non-empty string decision, a non-empty string node and positive integer bytes, got ${shape}` });
  }
  return { list, problems, valid: problems.length === 0 };
}

// Fresh records are the ones the base raise history does not carry yet: a
// consumed record (already in that history) never blocks a new raise on the
// same node, so only fresh records are validated and counted. A malformed
// entry carries no decision, so it is always fresh: it fails on its shape.
export function freshRaises(budget, base) {
  const baseHist = new Set(base?.raiseHistory ?? []);
  return normalizeRaise(budget).list.filter((r) => r.bad || !baseHist.has(r.decision));
}

// Growth of rule `k` between the base and the PR. `measures` is {pr, base}: the
// PR counts by rule, and a function measuring one base count on demand (it may
// build the base named core, so it runs only for a fresh rule raise). A count
// missing on either side is reported as `missing` and never as growth.
export function ruleGrowth(k, measures) {
  const pr = measures?.pr?.[k];
  if (!Number.isInteger(pr)) return { grown: false, missing: `no measured PR count of rules.${k}` };
  let count, why = "";
  try { count = measures.base(k); } catch (e) { why = ` (${e.message})`; }
  if (!Number.isInteger(count)) return { grown: false, missing: `no measured base count of rules.${k}${why}` };
  return { grown: pr > count, missing: null };
}

// Raise records (SZ §8.2): {decision, node, bytes}, validated only when they
// are FRESH (decision absent from the base raiseHistory). A record whose
// decision the base history already carries was consumed by the PR that merged
// it: it is inert (reported, never validated), so an ordinary PR never clears it
// and never fails on it, and it never blocks a fresh raise on the same node.
// A PR carries at most ONE fresh record: several would sum on a shared ancestor
// and make the allowance unauditable, so two or more fail. A fresh record needs
// a well-formed shape, the decision appended to the PR raiseHistory, the cap of
// its node raised by exactly bytes, and a base owner decision naming the node
// with the same bytes. A raise travels with its code: the raised node must also
// grow in this PR (PR gz > base gz; a rules.<k> ceiling compares rule
// counts, see ruleGrowth, and stays outside the byte DAG). rec.bytes then
// propagates up the budget DAG, so every ancestor of the raised node may grow by at most rec.bytes and
// its cap may rise at most that much, independent of which other caps moved or
// of a ratchet lowering.
export function checkRaise(budget, base, resolve, measured = null, baseRoot = null, ruleMeasures = null) {
  const { list, problems: shapeProblems } = normalizeRaise(budget);
  if (!base) return { notice: "G-0 bootstrap: no base size-budget.json; initial caps recorded by SZ-0a", problems: shapeProblems, consumed: [], authorized: [], bytesById: new Map() };
  const problems = [...shapeProblems], consumed = [], authorized = [], bytesById = new Map();
  const raised = raisedCaps(budget, base);
  const implied = impliedDerivedIds(budget, base);
  const baseHist = new Set(base.raiseHistory ?? []);
  const prHist = budget.raiseHistory ?? [];
  for (const rec of list) if (!rec.bad && baseHist.has(rec.decision)) consumed.push(rec);
  // Only fresh records are validated; a malformed one carries no usable
  // decision, and an entry that is not distinguishable from a consumed one is
  // judged fresh so it fails on its shape.
  const fresh = list.filter((r) => r.bad || !baseHist.has(r.decision));
  const keys = fresh.map((r) => (r.bad ? r.shape : `${r.decision} -> ${r.node}`));
  if (new Set(keys).size !== keys.length) problems.push({ fail: `raise carries the same record twice (${keys.join(", ")}); one raise, one record` });
  for (const rec of fresh) {
    if (rec.bad) continue;
    const sameNode = fresh.filter((x) => !x.bad && x.node === rec.node).length;
    if (sameNode > 1) {
      problems.push({ fail: `${rec.node}: raise carries ${sameNode} fresh records for ${rec.node}; a PR carries one raise per node (one decision, one node)` });
      continue;
    }
    if (!prHist.includes(rec.decision)) problems.push({ fail: `${rec.node}: decision ${rec.decision} must be appended to raiseHistory in the same PR` });
    const r = raised.find((x) => x.id === rec.node);
    if (!r || (r.newCap - r.oldCap) !== rec.bytes) {
      problems.push({ fail: `${rec.node}: raise record ${rec.decision} (bytes ${rec.bytes}) matches no cap increase of exactly bytes; a raise travels with its cap change in the same PR` });
      continue;
    }
    const d = resolve(rec.decision);
    if (!d || d.node !== rec.node || d.bytes !== rec.bytes) {
      problems.push({ fail: `${rec.node}: decision ${rec.decision} does not resolve to a base owner decision naming ${rec.node} with bytes ${rec.bytes}` });
      continue;
    }
    // The raise travels with the code that needs it: without a measured PR
    // build the node growth cannot be shown, so the gate fails closed.
    const isRule = rec.node.startsWith("rules.");
    const rule = isRule ? ruleGrowth(rec.node.slice("rules.".length), ruleMeasures) : null;
    const grown = isRule ? rule.grown : measured && baseRoot
      ? (measured.rows.find((x) => x.id === rec.node)?.gz ?? 0) > (evalBudget(base, baseRoot).rows.find((x) => x.id === rec.node)?.gz ?? 0)
      : false;
    if (!grown) {
      const reason = rule?.missing ?? (isRule || (measured && baseRoot) ? `no growth of ${rec.node} in this PR` : "no measured build to show growth");
      problems.push({ fail: `${rec.node}: raise ${rec.decision} finds ${reason}; a raise travels with the code that needs it` });
      continue;
    }
    if (!authorized.includes(rec.node)) authorized.push(rec.node);
    // A rule ceiling is a count, not bytes: it never enters the byte allowances.
    if (!isRule) bytesById.set(rec.node, rec.bytes);
  }
  for (const r of raised) {
    if (implied.has(r.id)) {
      if (!authorized.includes(r.id)) authorized.push(r.id);
      if (!bytesById.has(r.id)) bytesById.set(r.id, r.newCap - r.oldCap);
      continue;
    }
    if (!fresh.some((x) => !x.bad && x.node === r.id && x.bytes === r.newCap - r.oldCap)) {
      problems.push({ fail: `${r.id}: cap raised ${r.oldCap} -> ${r.newCap} B without an exact raise record (decision, node, bytes)` });
    }
  }
  // Propagate each authorized raise up the DAG: an ancestor may grow by at
  // most the bytes of the raises below it, and its increase over the base cap
  // may not exceed them either.
  const ancestors = ancestorsOf(budget);
  const baseCaps = budgetCaps(base);
  // An ancestor above several raised nodes may grow by at most the SUM of the
  // fresh record bytes below it; implied derived deltas never add to that sum.
  const below = new Map();
  for (const rec of fresh) {
    if (rec.bad || !authorized.includes(rec.node) || bytesById.get(rec.node) !== rec.bytes) continue;
    for (const id of ancestors.get(rec.node) ?? []) below.set(id, (below.get(id) ?? 0) + rec.bytes);
  }
  for (const [node, bytes] of [...bytesById]) {
    for (const id of ancestors.get(node) ?? []) {
      if (!authorized.includes(id)) authorized.push(id);
      const bound = Math.max(below.get(id) ?? 0, bytes);
      bytesById.set(id, Math.max(bytesById.get(id) ?? 0, bound));
      const delta = (budgetCaps(budget).get(id) ?? 0) - (baseCaps.get(id) ?? 0);
      if (delta > bound) problems.push({ fail: `${id}: cap rose ${delta} B over the base, above the ${bound} B raised below it` });
    }
  }
  return { problems, consumed, authorized, bytesById };
}

// Ancestors of every budget id in the DAG: a derived node or the families
// aggregate contains its components, so the growth of a component is the
// growth of every node above it.
export function ancestorsOf(budget) {
  const childOf = new Map();
  for (const n of budget.nodes ?? []) for (const id of n.derived ?? []) childOf.set(id, [...(childOf.get(id) ?? []), n.id]);
  for (const f of budget.families ?? []) childOf.set(f.id, [...(childOf.get(f.id) ?? []), budget.familiesNode?.id ?? "families"]);
  const out = new Map();
  for (const id of [...childOf.keys()]) {
    const up = new Set();
    const walk = (x) => { for (const p of childOf.get(x) ?? []) if (!up.has(p)) { up.add(p); walk(p); } };
    walk(id);
    out.set(id, [...up]);
  }
  return out;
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

// Non-array values compare by JSON, never spread: a malformed list fails the equality, not the gate.
const sortedList = (x) => (Array.isArray(x) ? [...x].sort() : (x ?? []));
const sameList = (a, b) => JSON.stringify(sortedList(a)) === JSON.stringify(sortedList(b));

// Budget structure pinned against the base (B2): namedBuild, projectionEnforced,
// raiseHistory, merged entries, every cap and all structure must be present and
// unchanged unless an authorized raise covers the exact cap increase; removing
// a node always fails. An authorized node stays pinned except for that cap.
// Lowering the reserve or an unbuilt family cap always fails. A ratchet
// lowering of a built node and the derived-ancestor recomputation it implies
// (or a leaf raise implies) are allowed. An unbuilt family gaining files
// (shipping) is planned progress and needs no raise, but the names stay
// pinned, the shipped files must not reuse another node's files, and the
// shipping cap is compared with the measured bytes (pass `measured` from
// evalBudget on the PR tree), never with the merged[] the PR declares.
export function checkStructure(budget, base, authorized = [], measured = null) {
  if (!base) return [];
  const shape = [...validateShape(budget), ...validateShape(base, "base budget")];
  if (shape.length) return shape.map((fail) => ({ fail }));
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
  // Records whose decision the base history already carries are consumed and
  // may stay, be dropped or be replaced: only a NEW record is bound to a
  // history append.
  const { list: raiseList, problems: raiseShape } = normalizeRaise(budget);
  const newRecs = raiseList.filter((r) => r.bad || !baseHist.includes(r.decision));
  problems.push(...raiseShape);
  if (!baseHist.every((d, i) => prHist[i] === d)) problems.push({ fail: `raiseHistory cleared or reordered; appended decisions only` });
  if (!prHist.every((d) => baseHist.includes(d) || newRecs.some((r) => !r.bad && r.decision === d))) problems.push({ fail: `raiseHistory names a decision with no raise record` });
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
    // A family already shipping is incremental: it may add artefacts and update
    // merged[] in a later PR, through the same-PR single raise when that grows
    // it, and freely when it does not (the cap still binds, and every entry is
    // checked against the measured bytes below).
    const grows = baseBuilt && !sameList(c.files, f.files);
    // A shipping family may add artefacts WITHOUT a raise while its measured
    // total stays within its cap; a raise is required only when that total
    // exceeds the cap, and the same-PR single-raise rule then applies.
    const grew = (measured?.rows ?? []).find((r) => r.id === f.id);
    const dropped = baseBuilt ? (f.files ?? []).filter((x) => !(c.files ?? []).includes(x)) : [];
    if (baseBuilt && ((c.files ?? []).length === 0 || c.unbuilt)) {
      problems.push({ fail: `family ${f.id} was shipped and lost its files; unlisting a shipped file evades every cap` });
    } else if (dropped.length) {
      problems.push({ fail: `family ${f.id} dropped shipped artefact ${dropped.join(", ")}; unlisting a shipped file evades every cap` });
    } else if (grows && auth(f.id)) {
      // Ownership is checked below for every growth, authorized or not.
    } else if (grows && grew && grew.status !== "ok" && grew.status !== "breach") {
      problems.push({ fail: `family ${f.id} adds artefacts without a measured gz (${grew.status}); the family total decides whether a raise is due` });
    } else if (grows && grew && grew.gz > c.cap) {
      problems.push({ fail: `family ${f.id} adds artefacts and measures ${grew.gz} B gz above its cap ${c.cap} B; an added artefact that grows the family past its cap needs the single raise of this PR` });
    } else if (!baseBuilt && !ships && !sameList(c.files, f.files)) {
      problems.push({ fail: `family ${f.id} files changed; shipping clears unbuilt and keeps names pinned` });
    }
    if (!ships && (c.unbuilt ?? false) !== (f.unbuilt ?? false)) problems.push({ fail: `family ${f.id} unbuilt changed; the unbuilt flag is pinned (shipping clears it once)` });
    if ((ships || grows) && (c.files ?? []).some((x) => (claimedFiles.get(x) ?? 0) > 1)) problems.push({ fail: `family ${f.id} ${ships ? "shipped against" : "adds"} a file already counted elsewhere` });
    if (!sameList(c.names, f.names)) problems.push({ fail: `family ${f.id} names changed; an authorized raise covers only the exact cap` });
    const merged = c.merged ?? [];
    const mergedChanged = JSON.stringify(merged) !== JSON.stringify(f.merged ?? []);
    if (!Array.isArray(c.merged)) problems.push({ fail: `family ${f.id} merged must be an array; invalid merged bytes corrupt the projection` });
    // An already shipping family updates merged[] freely: without growth the
    // measured check below still binds; with growth the raise above is required.
    else if (mergedChanged && !auth(f.id) && !ships && !baseBuilt) problems.push({ fail: `family ${f.id} merged entries changed without an authorized raise` });
    if (Array.isArray(c.merged) && (mergedChanged || ships)) for (const e of merged) {
      if (!e || typeof e !== "object" || Array.isArray(e) || typeof e.name !== "string" || !(c.names ?? []).includes(e.name) || !Number.isInteger(e.gz) || e.gz <= 0) {
        problems.push({ fail: `family ${f.id} merged entry must carry a name from its names and a positive integer gz; invalid merged bytes corrupt the projection` });
        break;
      }
    }
    // A merged[] name is unique, within its family and across families: the
    // projection keys entries by name, so a duplicate would silently overwrite
    // samples and corrupt the class means and the projected total.
    if (Array.isArray(c.merged)) {
      const seenMerged = new Set();
      for (const e of merged) {
        if (!e || typeof e !== "object" || typeof e.name !== "string") continue; // shape errors are reported above
        if (seenMerged.has(e.name)) { problems.push({ fail: `family ${f.id} merged names ${e.name} twice; a merged name is unique` }); break; }
        seenMerged.add(e.name);
      }
    }
    // SZ §8.2: the first PR that ships a family lowers its cap to the MEASURED
    // gz of its artefacts (no headroom), so a ship is exempt from the unbuilt
    // lowering ban. The allocation is spent, not kept: keeping part of it
    // fails. The comparison is against measured.rows, the bytes actually on
    // disk: merged[] is a declaration the PR writes, so a cap matching it would
    // only prove the PR agrees with itself.
    const shipRow = (measured?.rows ?? []).find((r) => r.id === f.id);
    if (ships && !shipRow) {
      problems.push({ fail: `family ${f.id} ships without a measured gz; shipping is judged against the measured artefacts, not merged[]` });
    } else if (ships && (c.unbuilt || !Array.isArray(c.merged) || c.merged.length === 0)) {
      problems.push({ fail: `family ${f.id} ships without a merged byte count; shipping needs the measured gz (a raise travels with the code that needs it)` });
    } else if (ships) {
      if (shipRow.status !== "ok") problems.push({ fail: `family ${f.id} ships but its artefacts are not measured (${shipRow.status}); shipping needs a built family` });
      else if (c.cap !== shipRow.gz) problems.push({ fail: `family ${f.id} ships at cap ${c.cap} B but its measured gz is ${shipRow.gz} B; a shipping cap equals the measured gz exactly (the ${f.cap} B allocation is not kept)` });
      else if (Array.isArray(c.merged)) {
        // First shipping validates merged[].gz exactly as a later PR does: a
        // record that disagrees with the bytes would only fail the next PR.
        const wrong = (measured?.merged ?? []).find((e) => e.family === f.id && e.measured !== e.recorded);
        if (wrong) problems.push({ fail: `family ${f.id} records ${wrong.recorded} B gz for ${wrong.name} but the measured gz is ${wrong.measured} B; a recorded gz is the measured gz` });
      }
    } else if (baseBuilt && Array.isArray(c.merged) && shipRow?.status === "ok") {
      // A recorded gz is a measurement the PR copies, never one it may adjust:
      // a later artefact under the same family is not in measured.rows yet, so
      // only the rows the gate measured are compared (the projection uses them).
      if (shipRow.gz > c.cap) problems.push({ fail: `family ${f.id} measures ${shipRow.gz} B gz above its cap ${c.cap} B; an added artefact that grows the family needs the single raise of this PR` });
      const wrong = (measured?.merged ?? []).find((e) => e.family === f.id && e.measured !== e.recorded);
      if (wrong) problems.push({ fail: `family ${f.id} records ${wrong.recorded} B gz for ${wrong.name} but the measured gz is ${wrong.measured} B; a recorded gz is the measured gz` });
    }
    capChange(f.id, f.cap, c.cap, { unbuilt: Boolean(f.unbuilt) && !ships });
  }
  for (const f of budget.families) {
    if (!base.families.some((x) => x.id === f.id)) problems.push({ fail: `family ${f.id} added without an authorized raise` });
  }
  // A name belongs to one family once: the projection keys merged entries by
  // name, so a duplicate would silently overwrite another family's bytes.
  const nameOwner = new Map();
  for (const f of budget.families ?? []) for (const n of f.names ?? []) {
    const owner = nameOwner.get(n);
    if (owner === f.id) problems.push({ fail: `family ${f.id} names ${n} twice; a name belongs to one family once` });
    else if (owner !== undefined) problems.push({ fail: `family ${f.id} names ${n} already listed by family ${owner}; a name belongs to one family once` });
    else nameOwner.set(n, f.id);
  }
  const mergedOwner = new Map();
  for (const f of budget.families ?? []) for (const e of (Array.isArray(f.merged) ? f.merged : [])) {
    const name = e?.name;
    if (typeof name !== "string") continue;
    if (mergedOwner.has(name)) problems.push({ fail: `family ${f.id} merged name ${name} is already merged by family ${mergedOwner.get(name)}; a merged name is unique` });
    else mergedOwner.set(name, f.id);
  }
  const prRules = isPlainObject(budget.rules) ? budget.rules : {};
  if (budget.rules !== undefined && !isPlainObject(budget.rules)) problems.push({ fail: "rules must be an object; the rule ceilings come from the base budget" });
  for (const k of Object.keys(isPlainObject(base.rules) ? base.rules : {})) {
    if (!(k in prRules)) { problems.push({ fail: `rule ${k} removed; removing a node fails` }); continue; }
    if (k === "note") continue;
    const br = base.rules[k], pr = prRules[k];
    if (!br || typeof br !== "object" || !pr || typeof pr !== "object") { problems.push({ fail: `rule ${k} must be an object in the base and the PR budget` }); continue; }
    const o = br.ceiling, n2 = pr.ceiling;
    if (n2 !== o) {
      if (!(auth(`rules.${k}`) && n2 > o) && !(typeof n2 === "number" && n2 < o)) problems.push({ fail: `rule ${k} ceiling changed ${o} -> ${n2} without an authorized raise` });
    }
    if (br.maxBytes !== undefined && pr.maxBytes !== br.maxBytes) problems.push({ fail: `rule ${k} maxBytes changed; the R6 threshold comes from the base budget` });
    if (br.exceptions !== undefined && !sameList(pr.exceptions, br.exceptions)) problems.push({ fail: `rule ${k} exceptions changed; the R6 exception list comes from the base budget` });
  }
  for (const k of Object.keys(prRules)) {
    if (!(k in (base.rules ?? {}))) problems.push({ fail: `rule ${k} added without an authorized raise` });
  }
  for (const k of Object.keys(base.classes ?? {})) {
    if (k === "note") continue;
    if (!budget.classes?.[k]) { problems.push({ fail: `projection class ${k} removed; removing a node fails` }); continue; }
    if (!sameList(budget.classes[k].members, base.classes[k].members)) problems.push({ fail: `projection class ${k} members changed; an authorized raise covers only the exact cap` });
  }
  return problems;
}

// No growth against the base CI build on the same runner: PR gz <= base gz for
// every budgeted node, with two exceptions. (1) A raise authorized by a Track
// decision consumed in this same PR may grow the raised node and every derived
// ancestor of it by at most the record bytes. (2) A family that flips from
// unbuilt to built (SZ §8.2 "new node") adds exactly its measured gz to its
// derived ancestors with a numeric base gz; that growth is allowed without a
// decision as long as every node stays within its cap. A base row that is
// missing fails closed; unbuilt/na rows are skipped.
export function compareBase(measured, baseRoot, budget, base, authorized = [], bytesById = new Map()) {
  if (!base) return { problems: [], noticed: true };
  const ref = { ...base, rules: budget.rules };
  const baseMeasured = evalBudget(ref, baseRoot);
  const baseRows = new Map(baseMeasured.rows.map((r) => [r.id, r]));
  const baseCapById = budgetCaps(base);
  const caps = budgetCaps(budget);
  const auth = authorized instanceof Set ? authorized : new Set(authorized);
  const bytes = (id) => (bytesById instanceof Map ? (bytesById.get(id) ?? 0) : 0);
  const baseBuilt = new Set(baseMeasured.rows.filter((r) => r.status === "ok" || r.status === "breach").map((r) => r.id));
  // Growth booked to family shipping: the ancestors, by id, of each family
  // that had no built artefact on the base and has one here.
  const ancestors = ancestorsOf(budget);
  const shippedBy = new Map();
  for (const f of budget.families ?? []) {
    if (baseBuilt.has(f.id)) continue;
    const row = measured.rows.find((r) => r.id === f.id);
    if (!row || (row.status !== "ok" && row.status !== "breach")) continue;
    for (const a of ancestors.get(f.id) ?? []) shippedBy.set(a, (shippedBy.get(a) ?? 0) + row.gz);
  }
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
    if (r.gz <= b.gz) continue;
    const raiseBytes = auth.has(r.id) ? bytes(r.id) : 0;
    const shipBytes = shippedBy.get(r.id) ?? 0;
    if (r.gz <= b.gz + raiseBytes + shipBytes) {
      if (shipBytes > 0 && r.gz > (caps.get(r.id) ?? 0)) problems.push({ fail: `${r.id}: ${r.gz} B gz exceeds cap ${caps.get(r.id)} B while a shipping family grows it` });
      continue;
    }
    const allow = raiseBytes + shipBytes;
    if (allow === 0) problems.push({ fail: `${r.id}: ${r.gz} B gz exceeds the base CI build ${b.gz} B (no growth, §8.2; needs a raise in this PR)` });
    else problems.push({ fail: `${r.id}: ${r.gz} B gz exceeds the base ${b.gz} B plus allowed growth ${allow} B` });
  }
  return { problems, skipped };
}

// Ratchet is report-only: the caller prints measured.ratchets as suggested
// lower caps; it never fails (with no growth, cap slack cannot be consumed silently).
export function ratchetFails(measured, baseRows, noRatchet = new Set()) {
  return [];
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
  console.log("usage: node tools/size-gate.mjs --base-root dir [--pr-root dir] [--budget path] [--named path] [--base-named path] [--allow-g0-bootstrap]");
  process.exit(0);
}

if (process.argv[1] && import.meta.url === (await import("node:url")).pathToFileURL(process.argv[1]).href) {
  const fail = (msg) => { console.log(`FAIL ${msg}`); process.exit(1); };
  // Fail closed on anything unexpected (malformed JSON, unreadable paths, pathological nesting): one
  // FAIL line and exit 1, never a pass and never a raw stack trace.
  const failClosed = (e) => fail(`size gate: malformed input or internal error: ${e?.name ?? "Error"}: ${String(e?.message ?? e).slice(0, 300)}`);
  process.on("uncaughtException", failClosed);
  process.on("unhandledRejection", failClosed);
  let judges;
  try {
    judges = loadBaseJudges(opt("--base-root", null), { bootstrap: has("--allow-g0-bootstrap") });
  } catch (e) { fail(e.message); }
  console.log(`judges from: ${judges.from}`);
  const root = resolve(opt("--pr-root", opt("--root", ROOT)));
  let budget;
  try { budget = loadBudget(opt("--budget", join(root, "size-budget.json"))); } catch (e) { failClosed(e); }
  const base = judges.baseBudget;
  const namedArg = opt("--named", null);
  let namedPath = namedArg;
  if (!namedPath) {
    try { namedPath = buildNamedCore(root, base ?? budget); }
    catch (e) { fail(`named core: ${e.message}`); }
  }
  // Shapes first: every judge below reads these containers without a guard.
  const shape = [...validateShape(budget), ...(base ? validateShape(base, "base budget") : [])];
  if (shape.length) {
    for (const f of shape) console.log(`FAIL shape: ${f}`);
    process.exit(1);
  }
  const measured = evalBudget(budget, root);
  const fails = [...measured.failures];
  for (const f of validateCeilings(budget)) fails.push(`ceilings: ${f}`);
  // Invalid ceilings stop the gate before any rule or structure comparison reads them.
  if (fails.some((f) => f.startsWith("ceilings: "))) {
    for (const f of fails) console.log(`FAIL ${f}`);
    process.exit(1);
  }
  // Rule gates on the named build (§7 counts; strict end values arrive later).
  let rules = null;
  try {
    rules = ruleCounts(readRegular(namedPath), { maxBytes: budget.rules?.r6?.maxBytes, exceptions: budget.rules?.r6?.exceptions });
  } catch (e) {
    fails.push(`rules: cannot read the named core ${namedPath}: ${e.message}; build it with: make size`);
  }
  if (rules) {
    for (const [k, v] of Object.entries(rules)) {
      const c = budget.rules?.[k]?.ceiling;
      if (!Number.isInteger(c)) fails.push(`rules.${k}: no ceiling in the budget; a measured rule needs one`);
      else if (v > c) fails.push(`rules.${k}: ${v} exceeds ceiling ${c}`);
    }
  }
  let panicSites = null;
  try { panicSites = countPanicSites(join(root, "kernel", "src")); }
  catch (e) { fails.push(`rules.r4: ${e.message}`); }
  const r4c = budget.rules?.r4?.ceiling;
  if (panicSites !== null && !Number.isInteger(r4c)) fails.push("rules.r4: no ceiling in the budget; a measured rule needs one");
  else if (panicSites !== null && panicSites > r4c) fails.push(`rules.r4: ${panicSites} panic sites exceed ceiling ${r4c}`);
  for (const p of checkIdentity(budget)) fails.push(`identity: ${p.fail}`);
  // Raise, structure and no-growth rules against the base (§8.1-§8.2).
  const baseDir = resolve(opt("--base-root"));
  const vias = new Set();
  const resolveDecision = (id) => {
    const r = resolveRaiseDecision(join(baseDir, ".track"), id);
    if (r) vias.add(r.via);
    return r;
  };
  // The base Track store is required only when the PR carries a FRESH raise; a
  // consumed record (decision already in the base history) is inert.
  const newRaises = freshRaises(budget, base);
  if (newRaises.length > 0 && !existsSync(join(baseDir, ".track", "events.jsonl"))) {
    fails.push(`raise: raises claimed but the base Track store is unreadable; failing closed`);
  }
  // Base rule counts, measured only when a fresh rules.<k> raise asks for them.
  let baseRules = null;
  const ruleMeasures = {
    pr: { ...rules, r4: panicSites },
    base: (k) => {
      if (k === "r4") return countPanicSites(join(baseDir, "kernel", "src"));
      baseRules ??= ruleCounts(readRegular(opt("--base-named", null) ?? buildNamedCore(baseDir, base)), { maxBytes: base.rules?.r6?.maxBytes, exceptions: base.rules?.r6?.exceptions });
      return baseRules[k];
    },
  };
  const { problems: raiseProblems, notice, consumed, authorized, bytesById } = checkRaise(budget, base, resolveDecision, measured, baseDir, ruleMeasures);
  if (notice) console.log(`note: ${notice}`);
  for (const c of consumed) console.log(`note: raise ${c.decision} on ${c.node} (${c.bytes} B) is consumed (already in the base raise history); ignored`);
  if (newRaises.length > 0) {
    console.log(`note: raise decisions resolved via ${vias.size > 0 ? [...vias].join(", ") : "no resolved decision"} (track CLI when on PATH, else the base .track events)`);
  }
  for (const p of raiseProblems) fails.push(`raise: ${p.fail}`);
  for (const r of measured.ratchets) console.log(`ratchet (report-only): ${r}`);
  for (const p of checkStructure(budget, base, authorized, measured)) fails.push(`structure: ${p.fail}`);
  // A structure error means the budget cannot be read as intended, so the
  // projection is refused rather than computed from a model the gate rejected:
  // a malformed or null merged[] entry must never reach it. Every error found
  // so far is printed first, so one run still reports the whole picture.
  if (fails.length > 0) {
    for (const f of fails) console.log(`FAIL ${f}`);
    process.exit(1);
  }
  const cmp = compareBase(measured, baseDir, budget, base, authorized, bytesById);
  for (const p of (cmp.problems ?? [])) fails.push(`base: ${p.fail}`);
  if (cmp.skipped) console.log(`note: no-growth check skipped for ${cmp.skipped} row(s) without a base build (CI builds both)`);
  const proj = projection(budget, measured);
  if (budget.projectionEnforced && proj.status === "fail") fails.push(`projection: ${proj.total} B exceeds ${proj.target} B at parity`);
  console.log(formatTable(budget, measured, proj));
  console.log(`panic sites (R4): ${panicSites ?? "n/a"} / ${budget.rules?.r4?.ceiling ?? "n/a"}`);
  if (rules) console.log(`named core rules: ${Object.entries(rules).map(([k, v]) => `${k}=${v}/${budget.rules?.[k]?.ceiling ?? "n/a"}`).join(" ")}`);
  if (fails.length > 0) {
    for (const f of fails) console.log(`FAIL ${f}`);
    process.exit(1);
  }
  console.log("size gate: OK");
}
