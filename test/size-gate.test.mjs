// Size gate tests (lot SZ-0a). Hermetic: fixtures are generated at runtime under
// the worktree tmp/ (git-ignored); no dist/ build is needed. Run with:
// node --test test/size-gate.test.mjs
import { strict as assert } from "node:assert";
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import * as gate from "../tools/size-gate.mjs";
import { budgetCaps, checkIdentity, checkRaise, checkRaiseScope, checkStructure, classOf, compareBase, countPanicSites, discoverChangedFiles, evalBudget, loadBaseJudges, loadBudget, projection, raisedCaps, resolveRaiseDecision, ruleCounts } from "../tools/size-gate.mjs";
import { demangle, genericKey, parseWasm } from "../tools/wasm-sections.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const TMP = join(ROOT, "tmp", "size-gate-fixtures");

const uleb = (v) => {
  const out = [];
  do { const b = v & 0x7f; v >>>= 7; out.push(v ? b | 0x80 : b); } while (v);
  return out;
};
const str = (s) => [...uleb(Buffer.byteLength(s)), ...Buffer.from(s)];
const section = (id, payload) => [id, ...uleb(payload.length), ...payload];

// Minimal valid core: two functions with plain names; nop bodies of given sizes.
function tinyWasm(specs) {
  const names = [];
  const bodies = specs.map(([name, size], i) => {
    names.push(...uleb(i), ...str(name));
    return [...uleb(size), 0x00, ...new Array(size - 2).fill(0x01), 0x0b];
  });
  const namePayload = [...str("name"), 0x01, ...uleb(2 + names.length), ...uleb(specs.length), ...names];
  return Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
    ...section(1, [0x01, 0x60, 0x00, 0x00]),
    ...section(3, [0x02, 0x00, 0x00]),
    ...section(7, [0x01, ...str("run"), 0x00, 0x00]),
    ...section(0, namePayload),
    ...section(10, [...uleb(specs.length), ...bodies.flat()])]);
}

const fixtureBudget = (over = {}) => ({
  targets: { pTotal: 176000, pCold: 87500 },
  nodes: [
    { id: "eager", files: ["js/eager.js"], cap: 1000 },
    { id: "core", files: ["js/core.wasm"], cap: 1000 },
    { id: "reserve", files: [], cap: 5000 },
    { id: "p-total", derived: ["eager", "core", "families", "reserve"], cap: 100000 },
    ...(over.nodes ?? []),
  ],
  familiesNode: { id: "families", cap: 74500 },
  families: [{ id: "fs", cap: 7000, files: [], unbuilt: true, names: ["cat", "ls"], merged: [] }, ...(over.families ?? [])],
  classes: { simple: { members: ["cat"] }, medium: { members: ["ls"] }, heavy: { members: [] } },
  rules: { r1: { ceiling: 49 }, r3: { ceiling: 61 }, r5: { ceiling: 6 }, r6: { ceiling: 21 }, r10: { ceiling: 266 }, r4: { ceiling: 3409 } },
  raise: over.raise ?? [],
  raiseHistory: over.raiseHistory ?? [],
  ...over.budget,
});

function fixtureRoot(t, files) {
  const dir = join(TMP, t.name.replaceAll(/\W+/g, "-"));
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  for (const [rel, content] of Object.entries(files)) {
    mkdirSync(join(dir, dirname(rel)), { recursive: true });
    writeFileSync(join(dir, rel), content);
  }
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

test("wasm parser reads sections, body sizes and plain names", () => {
  const w = parseWasm(tinyWasm([["alpha", 2], ["beta", 70]]));
  assert.equal(w.hasNameSection, true);
  assert.equal(w.functions.length, 2);
  assert.deepEqual([w.functions[0].bodySize, w.functions[1].bodySize], [2, 70]);
  assert.deepEqual([w.functions[0].name, w.functions[1].name], ["alpha", "beta"]);
});

test("demangle handles legacy, v0 and plain names; genericKey strips args", () => {
  assert.equal(demangle("_ZN3foo3barE"), "foo::bar");
  assert.equal(demangle("plain"), "plain");
  assert.equal(genericKey("crate::KVec<alloc::vec::Vec<u8>>"), "crate::KVec");
  assert.ok(demangle("_RNvCsGIExRX8pES_7___rustc12___rust_alloc").includes("__rustc"));
});

test("ruleCounts groups generics and matches symbols", () => {
  const specs = [...Array(5).fill(["crate::KVec<u8>", 70]), ["other", 70], ["x::drop_in_place::y", 70], ["z::core::fmt::w", 70], ["big", 6001]];
  const r = ruleCounts(tinyWasm(specs));
  assert.equal(r.r1, 1);
  assert.equal(r.r10, 1);
  assert.equal(r.r3, 1);
  assert.equal(r.r6, 1);
});

test("evalBudget passes within caps and reports unbuilt families", (t) => {
  const dir = fixtureRoot(t, { "js/eager.js": Buffer.from("x".repeat(100)), "js/core.wasm": tinyWasm([["a", 2]]) });
  const m = evalBudget(fixtureBudget(), dir);
  assert.deepEqual(m.failures, []);
  assert.equal(m.rows.find((r) => r.id === "families").status, "unbuilt");
});

test("a cap breach fails the gate", (t) => {
  const dir = fixtureRoot(t, { "js/eager.js": Buffer.from("x".repeat(100)), "js/core.wasm": tinyWasm([["a", 2]]) });
  const budget = fixtureBudget();
  budget.nodes.find((n) => n.id === "eager").cap = 1;
  const m = evalBudget(budget, dir);
  assert.equal(m.rows.find((r) => r.id === "eager").status, "breach");
  assert.match(m.failures.join("\n"), /eager: \d+ B gz exceeds cap 1 B/);
});

test("a missing shipped file fails with a build hint", (t) => {
  const dir = fixtureRoot(t, {});
  const m = evalBudget(fixtureBudget(), dir);
  assert.match(m.failures.join("\n"), /run make build first/);
});

test("a shrink of more than 0.5% is a ratchet due", (t) => {
  const dir = fixtureRoot(t, { "js/eager.js": Buffer.from("x".repeat(100)), "js/core.wasm": tinyWasm([["a", 2]]) });
  const m = evalBudget(fixtureBudget(), dir);
  assert.ok(m.ratchets.some((r) => r.startsWith("eager:")), m.ratchets.join("\n"));
});

test("raise needs an exact single-use Track decision, not a commit substring", (t) => {
  assert.equal(typeof gate.isRecordedOnBase, "undefined");
  const track = fixtureRoot(t, {});
  const decision = (id, sizeRaise, outcome = { to: "go" }, selected = "approve") => JSON.stringify({ aggregate: "decision", aggregateId: id, type: "decision.created", payload: { accountable: "owner", sizeRaise, dossier: { options: [{ id: "approve", sizeRaise }, { id: "reject" }], recommendation: { optionId: "approve" } } } }) + "\n" + JSON.stringify({ aggregate: "decision", aggregateId: id, type: "decision.option-selected", payload: { optionId: selected, ...(selected === "approve" ? { sizeRaise } : {}) } }) + "\n" + JSON.stringify({ aggregate: "decision", aggregateId: id, type: "decision.outcome", payload: outcome }) + "\n";
  writeFileSync(join(track, "events.jsonl"), decision("D1", { node: "core", oldCap: 1000, newCap: 1001 }) + decision("D2", { node: "core", oldCap: 1000, newCap: 1002 }));
  const resolve = (id) => resolveRaiseDecision(track, id, { runCli: () => null });
  assert.deepEqual(resolve("D1"), { node: "core", oldCap: 1000, newCap: 1001, via: "file" });
  assert.equal(resolve("D0"), null);
  const base = fixtureBudget();
  const raised = (recs, hist, cap = 1001) => {
    const b = fixtureBudget({ raise: recs, raiseHistory: hist });
    b.nodes.find((n) => n.id === "core").cap = cap;
    return checkRaise(b, base, resolve);
  };
  assert.match(raised([], []).problems.map((p) => p.fail).join(), /without an exact raise record/);
  assert.deepEqual(raised([{ decision: "D1", node: "core", oldCap: 1000, newCap: 1001 }], ["D1"]).problems, []);
  assert.match(raised([{ decision: "D2", node: "core", oldCap: 1000, newCap: 1001 }], ["D2"]).problems.map((p) => p.fail).join(), /does not resolve/);
  assert.match(raised([{ decision: "D1", node: "core", oldCap: 1000, newCap: 1001 }, { decision: "D1", node: "eager", oldCap: 1000, newCap: 1001 }], ["D1"]).problems.map((p) => p.fail).join(), /one node change only/);
  const reused = fixtureBudget({ raise: [{ decision: "D1", node: "core", oldCap: 1000, newCap: 1001 }], raiseHistory: ["D1"] });
  reused.nodes.find((n) => n.id === "core").cap = 1001;
  assert.match(checkRaise(reused, { ...base, raiseHistory: ["D1"] }, resolve).problems.map((p) => p.fail).join(), /already in the raise history/);
  assert.equal(checkRaise(raised([], []).problems && fixtureBudget(), null, resolve).problems[0].notice.includes("initial caps"), true);
});

test("projection counts the larger of share and class mean, partly built included", (t) => {
  const dir = fixtureRoot(t, { "js/eager.js": Buffer.from("x"), "js/core.wasm": tinyWasm([["a", 2]]) });
  const m = evalBudget(fixtureBudget(), dir);
  const p = projection(fixtureBudget(), m);
  assert.equal(p.status, "unproven");
  assert.ok(p.names.some((n) => n.name === "cat"), p.names.map((n) => n.name).join(","));
  const tiny = fixtureBudget({ budget: { targets: { pTotal: 1, pCold: 1 } } });
  assert.equal(projection(tiny, evalBudget(tiny, dir)).status, "fail");
  const withMean = fixtureBudget({ budget: { classes: { simple: { members: ["cat", "ls"] }, medium: { members: [] }, heavy: { members: [] } } } });
  withMean.families[0].merged = [{ name: "cat", gz: 6000 }];
  const pm = projection(withMean, evalBudget(withMean, dir));
  assert.equal(pm.names.find((n) => n.name === "ls").counted, 6000);
  const passAll = fixtureBudget({ budget: { targets: { pTotal: 1000000, pCold: 1 } } });
  passAll.families[0].merged = [{ name: "cat", gz: 10 }, { name: "ls", gz: 10 }];
  assert.equal(projection(passAll, evalBudget(passAll, dir)).status, "pass");
});

test("countPanicSites counts documented occurrences", (t) => {
  const dir = fixtureRoot(t, { "kernel/src/a.rs": "fn f() { x.unwrap(); panic!(\"boom\"); }\n// unwrap( in a comment still counts\n", "kernel/src/b.txt": "unwrap() ignored: not rust" });
  assert.equal(countPanicSites(join(dir, "kernel", "src")), 3);
});

test("the CLI fails on a cap breach and passes when clean", (t) => {
  const make = (cap) => {
    const dir = join(TMP, `cli-${cap}`);
    rmSync(dir, { recursive: true, force: true });
    mkdirSync(join(dir, "js", "x"), { recursive: true });
    mkdirSync(join(dir, "kernel", "src"), { recursive: true });
    const eager = Buffer.from("x".repeat(100));
    const core = tinyWasm([["a", 2]]);
    writeFileSync(join(dir, "js", "eager.js"), eager);
    writeFileSync(join(dir, "js", "core.wasm"), core);
    writeFileSync(join(dir, "kernel", "src", "a.rs"), "fn f() {}\n");
    writeFileSync(join(dir, "named.wasm"), tinyWasm([["a", 2]]));
    if (cap === "exact") cap = gzipSync(eager, { level: 9 }).length;
    const coreCap = cap === 1 ? 1000 : gzipSync(core, { level: 9 }).length;
    const budget = { ...fixtureBudget(), nodes: fixtureBudget().nodes.map((n) => (n.id === "eager" ? { ...n, cap } : n.id === "core" ? { ...n, cap: coreCap } : n)) };
    budget.familiesNode.cap = budget.families.reduce((s, f) => s + f.cap, 0);
    const capById = new Map([...budget.nodes.map((n) => [n.id, n.cap]), ["families", budget.familiesNode.cap], ...budget.families.map((f) => [f.id, f.cap])]);
    for (const n of budget.nodes.filter((n) => n.derived)) {
      n.cap = n.derived.reduce((s, id) => s + (capById.get(id) ?? 0), 0);
      capById.set(n.id, n.cap);
    }
    budget.rules = { r1: { ceiling: 0 }, r3: { ceiling: 0 }, r5: { ceiling: 0 }, r6: { ceiling: 0 }, r10: { ceiling: 0 }, r4: { ceiling: 0 } };
    writeFileSync(join(dir, "size-budget.json"), JSON.stringify(budget));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    return dir;
  };
  const baseOf = (dir) => {
    const base = join(TMP, `cli-base-${dir.split("/").pop()}`);
    rmSync(base, { recursive: true, force: true });
    mkdirSync(join(base, "tools"), { recursive: true });
    writeFileSync(join(base, "size-budget.json"), JSON.stringify(fixtureBudget()));
    writeFileSync(join(base, "tools", "size-gate.mjs"), "// base judge\n");
    writeFileSync(join(base, "tools", "wasm-sections.mjs"), "// base parser\n");
    t.after(() => rmSync(base, { recursive: true, force: true }));
    return base;
  };
  const run = (dir) => spawnSync("node", [join(ROOT, "tools", "size-gate.mjs"), "--base-root", baseOf(dir), "--pr-root", dir, "--budget", join(dir, "size-budget.json"), "--named", join(dir, "named.wasm")], { encoding: "utf8" });
  const breachDir = make(1);
  const breached = run(breachDir);
  assert.notEqual(breached.status, 0);
  assert.match(breached.stdout, /FAIL eager: \d+ B gz exceeds cap 1 B/);
  const cleanDir = make("exact");
  const clean = run(cleanDir);
  assert.equal(clean.status, 0, clean.stdout + clean.stderr);
  assert.match(clean.stdout, /size gate: OK/);
  const noBase = spawnSync("node", [join(ROOT, "tools", "size-gate.mjs"), "--pr-root", cleanDir], { encoding: "utf8" });
  assert.notEqual(noBase.status, 0);
  assert.match(noBase.stdout, /missing --base-root/);
});

test("repo budget loads and the real kernel tree matches the R4 ceiling", () => {
  const budget = loadBudget(join(ROOT, "size-budget.json"));
  assert.equal(budget.targets.pTotal, 176000);
  assert.equal(budget.families.length, 13);
  assert.ok(countPanicSites(join(ROOT, "kernel", "src")) <= budget.rules.r4.ceiling);
  const names = budget.families.flatMap((f) => f.names);
  const members = Object.values(budget.classes).filter((c) => c.members).flatMap((c) => c.members);
  assert.deepEqual([...names].sort(), [...members].sort());
  assert.deepEqual(checkIdentity(budget), []);
  assert.deepEqual(checkStructure(budget, budget, []), []);
});

test("base judges fail closed; only the G-0 bootstrap proceeds without them", (t) => {
  assert.throws(() => loadBaseJudges(join(TMP, "no-such-base")), /missing --base-root/);
  const pre = fixtureRoot(t, {});
  assert.throws(() => loadBaseJudges(pre), /base judges missing/);
  mkdirSync(join(pre, "tools"), { recursive: true });
  writeFileSync(join(pre, "size-budget.json"), "{}");
  writeFileSync(join(pre, "tools", "size-gate.mjs"), "x");
  writeFileSync(join(pre, "tools", "wasm-sections.mjs"), "x");
  const ok = loadBaseJudges(pre);
  assert.equal(ok.bootstrap, false);
  assert.match(ok.from, /base judges/);
  const boot = loadBaseJudges(fixtureRoot(t, {}), { bootstrap: true });
  assert.equal(boot.bootstrap, true);
  assert.equal(boot.baseBudget, null);
  const makefile = readFileSync(join(ROOT, "Makefile"), "utf8");
  assert.match(makefile, /SIZE_BASE_ROOT/);
  assert.match(makefile, /--base-root/);
  assert.match(makefile, /--allow-g0-bootstrap/);
  const yml = readFileSync(join(ROOT, ".github", "workflows", "check.yml"), "utf8");
  assert.match(yml, /tmp\/size-base/);
  assert.match(yml, /--allow-g0-bootstrap/);
});

test("structure pins nodes and files; removal and unlisting fail", () => {
  const base = fixtureBudget();
  assert.deepEqual(checkStructure(base, base, []), []);
  const removed = fixtureBudget();
  removed.families = [];
  assert.match(checkStructure(removed, base, []).map((p) => p.fail).join(), /removed/);
  const unlisted = fixtureBudget();
  unlisted.nodes.find((n) => n.id === "core").files = ["js/other.wasm"];
  assert.match(checkStructure(unlisted, base, []).map((p) => p.fail).join(), /structure changed/);
  assert.deepEqual(checkStructure(unlisted, base, ["core"]), []);
  const shipped = fixtureBudget();
  shipped.nodes.find((n) => n.id === "eager").files = [];
  const dir = join(TMP, "struct-empty");
  assert.match(evalBudget(shipped, dir).failures.join(), /no files entry/);
});

test("measured totals include unbuilt families and the reserve at their caps", (t) => {
  const dir = fixtureRoot(t, { "js/eager.js": Buffer.from("x"), "js/core.wasm": tinyWasm([["a", 2]]) });
  const b = fixtureBudget();
  const m = evalBudget(b, dir);
  const row = (id) => m.rows.find((r) => r.id === id);
  assert.equal(row("reserve").gz, 5000);
  assert.equal(row("fs").gz, 7000);
  assert.equal(row("families").gz, 7000);
  assert.equal(row("p-total").gz, row("eager").gz + row("core").gz + 7000 + 5000);
  assert.match(checkIdentity({ targets: { pTotal: 176001, pCold: 87500 } }).map((p) => p.fail).join(), /176000/);
  const grown = fixtureBudget();
  grown.nodes.find((n) => n.id === "eager").cap = 100000;
  const cmp = compareBase(m, dir, grown, grown, []);
  assert.equal(cmp.problems.length, 0);
  assert.equal(cmp.skipped, 0);
});
