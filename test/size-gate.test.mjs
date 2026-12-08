// Size gate tests (lot SZ-0a). Hermetic: fixtures are generated at runtime under
// the worktree tmp/ (git-ignored); no dist/ build is needed. Run with:
// node --test test/size-gate.test.mjs
import { strict as assert } from "node:assert";
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import * as gate from "../tools/size-gate.mjs";
import { budgetCaps, checkIdentity, checkRaise, checkRaiseScope, checkStructure, classOf, compareBase, countPanicSites, discoverChangedFiles, evalBudget, impliedDerivedIds, loadBaseJudges, loadBudget, namedCoreFlags, projection, raisedCaps, ratchetFails, resolveRaiseDecision, ruleCounts, validateCeilings } from "../tools/size-gate.mjs";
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
    { id: "lazy", files: ["js/eager.js"], cap: 500 },
    { id: "js-graph", derived: ["eager", "lazy"], cap: 1500 },
    { id: "core", files: ["js/core.wasm"], cap: 1000 },
    { id: "reserve", files: [], cap: 5000 },
    { id: "p-total", derived: ["js-graph", "core", "families", "reserve"], cap: 82000 },
    { id: "p-cold", derived: ["eager", "core"], cap: 2000 },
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

test("genericKey ignores return arrows and keeps trait-impl segments", () => {
  assert.equal(genericKey("crate::Wrapper<fn(u8) -> u8>::call"), "crate::Wrapper::call");
  assert.equal(genericKey("crate::Wrapper<fn(u8) -> u16>::call"), "crate::Wrapper::call");
  assert.equal(genericKey("crate::mod::<crate::Foo<u8> as Bar<u16>>::method"), "crate::mod::<crate::Foo as Bar>::method");
});

test("demangle marks over-deep v0 symbols unparsed instead of corrupting them", () => {
  let body = "C1x";
  for (let k = 0; k < 60; k++) body = "Nt" + body + "1m";
  const name = "_R" + body;
  assert.equal(demangle(name), name);
  assert.equal(demangle("_RNtC3foo1m"), "foo::m");
});

test("ruleCounts groups generics and matches symbols", () => {
  const specs = [...Array(5).fill(["crate::KVec<u8>", 70]), ["other", 70], ["x::drop_in_place::y", 70], ["z::core::fmt::w", 70], ["big", 6001]];
  const r = ruleCounts(tinyWasm(specs));
  assert.equal(r.r1, 1);
  assert.equal(r.r10, 1);
  assert.equal(r.r3, 1);
  assert.equal(r.r6, 1);
});

test("R6 exceptions match the hash-stripped demangled name", () => {
  const v0name = "_RNtC3foo17h0123456789abcdef";
  assert.equal(demangle(v0name), "foo::h0123456789abcdef");
  assert.equal(ruleCounts(tinyWasm([[v0name, 70]]), { maxBytes: 60, exceptions: ["foo"] }).r6, 0);
  assert.equal(ruleCounts(tinyWasm([[v0name, 70]]), { maxBytes: 60, exceptions: [] }).r6, 1);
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
  const decision = (id, sizeRaise, outcome = { to: "go" }, selected = "approve") => JSON.stringify({ aggregate: "decision", aggregateId: id, by: "human:owner", type: "decision.created", payload: { accountable: "owner", sizeRaise, dossier: { options: [{ id: "approve", sizeRaise }, { id: "reject" }], recommendation: { optionId: "approve" } } } }) + "\n" + JSON.stringify({ aggregate: "decision", aggregateId: id, by: "human:owner", type: "decision.option-selected", payload: { optionId: selected, ...(selected === "approve" ? { sizeRaise } : {}) } }) + "\n" + JSON.stringify({ aggregate: "decision", aggregateId: id, by: "human:owner", type: "decision.outcome", payload: outcome }) + "\n";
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
  assert.equal(p.total, Math.round(m.rows.find((r) => r.id === "js-graph").gz + m.rows.find((r) => r.id === "core").gz + 7000 + 5000));
  const tiny = fixtureBudget({ budget: { targets: { pTotal: 1, pCold: 1 } } });
  assert.equal(projection(tiny, evalBudget(tiny, dir)).status, "fail");
  const oneSample = fixtureBudget({ budget: { classes: { simple: { members: ["cat", "ls"] }, medium: { members: [] }, heavy: { members: [] } } } });
  oneSample.families[0].merged = [{ name: "cat", gz: 6000 }];
  assert.equal(projection(oneSample, evalBudget(oneSample, dir)).names.find((n) => n.name === "ls").counted, 3500);
  const withMean = fixtureBudget({ budget: { classes: { simple: { members: ["cat", "ls", "c2", "c3"] }, medium: { members: [] }, heavy: { members: [] } } } });
  withMean.families[0].merged = [{ name: "cat", gz: 6000 }, { name: "c2", gz: 6000 }, { name: "c3", gz: 6000 }];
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
    const budget = { ...fixtureBudget(), nodes: fixtureBudget().nodes.map((n) => (n.id === "eager" ? { ...n, cap } : n.id === "lazy" ? { ...n, cap: gzipSync(eager, { level: 9 }).length } : n.id === "core" ? { ...n, cap: coreCap } : n)) };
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
    mkdirSync(join(base, "js"), { recursive: true });
    writeFileSync(join(base, "size-budget.json"), JSON.stringify(fixtureBudget()));
    writeFileSync(join(base, "tools", "size-gate.mjs"), "// base judge\n");
    writeFileSync(join(base, "tools", "wasm-sections.mjs"), "// base parser\n");
    writeFileSync(join(base, "js", "eager.js"), Buffer.from("x".repeat(100)));
    writeFileSync(join(base, "js", "core.wasm"), tinyWasm([["a", 2]]));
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
  assert.deepEqual(validateCeilings(budget), []);
  assert.ok(budget.namedBuild.namedCoreBuild.includes("cp tmp/size-target/"), budget.namedBuild.namedCoreBuild);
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
  assert.match(yml, /tmp\/size-base\/tools\/fetch-tools\.mjs/);
  assert.match(yml, /make check/);
  assert.doesNotMatch(yml, /size-gate\.mjs --base-root/);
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
  assert.match(checkStructure(unlisted, base, ["core"]).map((p) => p.fail).join(), /structure changed/);
  const raisedCap = fixtureBudget();
  raisedCap.nodes.find((n) => n.id === "core").cap = 1001;
  assert.match(checkStructure(raisedCap, base, []).map((p) => p.fail).join(), /cap raised 1000 -> 1001/);
  assert.deepEqual(checkStructure(raisedCap, base, ["core"]), []);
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
  assert.equal(row("p-total").gz, row("js-graph").gz + row("core").gz + 7000 + 5000);
  assert.match(checkIdentity({ targets: { pTotal: 176001, pCold: 87500 } }).map((p) => p.fail).join(), /176000/);
  const grown = fixtureBudget();
  grown.nodes.find((n) => n.id === "eager").cap = 100000;
  const cmp = compareBase(m, dir, grown, grown, []);
  assert.equal(cmp.problems.length, 0);
  assert.equal(cmp.skipped, 0);
});

test("checkIdentity enforces every derived and families cap sum (B5)", () => {
  const budget = loadBudget(join(ROOT, "size-budget.json"));
  assert.equal(budget.nodes.find((n) => n.id === "js-graph").cap, 32007);
  assert.equal(budget.nodes.find((n) => n.id === "core").cap, 421847);
  assert.equal(budget.familiesNode.cap, 74500);
  assert.equal(budget.nodes.find((n) => n.id === "reserve").cap, 5000);
  assert.equal(32007 + 421847 + 74500 + 5000, 533354);
  assert.equal(budget.nodes.find((n) => n.id === "p-total").cap, 533354);
  assert.deepEqual(checkIdentity(budget), []);
  const lowTotal = JSON.parse(JSON.stringify(budget));
  lowTotal.nodes.find((n) => n.id === "p-total").cap = 531354;
  assert.match(checkIdentity(lowTotal).map((p) => p.fail).join("\n"), /p-total: cap 531354 B does not equal the sum/);
  const lowFam = JSON.parse(JSON.stringify(budget));
  lowFam.familiesNode.cap = 74499;
  assert.match(checkIdentity(lowFam).map((p) => p.fail).join("\n"), /families: cap 74499 B/);
  const lowJs = JSON.parse(JSON.stringify(budget));
  lowJs.nodes.find((n) => n.id === "js-graph").cap = 32006;
  assert.match(checkIdentity(lowJs).map((p) => p.fail).join("\n"), /js-graph: cap 32006 B does not equal the sum/);
  const unknown = JSON.parse(JSON.stringify(budget));
  unknown.nodes.find((n) => n.id === "js-graph").derived = ["eager", "nope"];
  assert.match(checkIdentity(unknown).map((p) => p.fail).join("\n"), /js-graph: unknown component/);
  assert.deepEqual(checkIdentity({ targets: { pTotal: 176000, pCold: 87500 } }), []);
});

test("unclassified projection names are unproven, never pass (B4)", (t) => {
  const dir = fixtureRoot(t, { "js/eager.js": Buffer.from("x"), "js/core.wasm": tinyWasm([["a", 2]]) });
  const b = fixtureBudget({ budget: { classes: { simple: { members: ["cat"] }, medium: { members: [] }, heavy: { members: [] } }, targets: { pTotal: 1000000, pCold: 1 } } });
  b.families[0].merged = [{ name: "cat", gz: 10 }];
  const p = projection(b, evalBudget(b, dir));
  assert.ok(p.names.some((n) => n.name === "ls" && n.class === null));
  assert.equal(p.status, "unproven");
  assert.notEqual(p.status, "pass");
  const tiny = fixtureBudget({ budget: { classes: { simple: { members: ["cat"] }, medium: { members: [] }, heavy: { members: [] } }, targets: { pTotal: 1, pCold: 1 } } });
  assert.equal(projection(tiny, evalBudget(tiny, dir)).status, "fail");
});

test("raises resolve through the track CLI when present, else the base file (B3)", (t) => {
  const track = fixtureRoot(t, {});
  const raise = { node: "core", oldCap: 1000, newCap: 1001 };
  const evts = (id) => [
    { aggregate: "decision", aggregateId: id, by: "human:owner", type: "decision.created", payload: { accountable: "owner", sizeRaise: raise, dossier: { options: [{ id: "approve", sizeRaise: raise }, { id: "reject" }] } } },
    { aggregate: "decision", aggregateId: id, by: "human:owner", type: "decision.option-selected", payload: { optionId: "approve" } },
    { aggregate: "decision", aggregateId: id, by: "human:owner", type: "decision.outcome", payload: { to: "go" } },
  ];
  writeFileSync(join(track, "events.jsonl"), evts("D9").map((e) => JSON.stringify(e)).join("\n") + "\n");
  const fileOnly = (id) => resolveRaiseDecision(track, id, { runCli: () => null });
  assert.deepEqual(fileOnly("D9"), { ...raise, via: "file" });
  const viaCli = (id) => resolveRaiseDecision(track, id, { runCli: () => JSON.stringify(evts("D9")) });
  assert.deepEqual(viaCli("D9"), { ...raise, via: "cli" });
  assert.equal(resolveRaiseDecision(track, "D9", { runCli: () => "not json" }), null);
  assert.equal(resolveRaiseDecision(join(track, "missing"), "D9", { runCli: () => null }), null);
});

test("only the selected option approving the raise resolves (B3)", (t) => {
  const track = fixtureRoot(t, {});
  const raise = { node: "core", oldCap: 1000, newCap: 1001 };
  const other = { node: "core", oldCap: 1000, newCap: 1002 };
  const write = (id, { selected, outcome, createdRaise = raise, dossier = true }) => {
    const lines = [JSON.stringify({ aggregate: "decision", aggregateId: id, by: "human:owner", type: "decision.created", payload: { accountable: "owner", sizeRaise: createdRaise, ...(dossier ? { dossier: { options: [{ id: "approve", sizeRaise: raise }, { id: "reject", sizeRaise: other }] } } : {}) } })];
    if (selected) lines.push(JSON.stringify({ aggregate: "decision", aggregateId: id, by: "human:owner", type: "decision.option-selected", payload: { optionId: selected } }));
    if (outcome) lines.push(JSON.stringify({ aggregate: "decision", aggregateId: id, by: "human:owner", type: "decision.outcome", payload: outcome }));
    return lines.join("\n") + "\n";
  };
  writeFileSync(join(track, "events.jsonl"),
    write("D-ok", { selected: "approve", outcome: { to: "go" } }) +
    write("D-wrong", { selected: "reject", outcome: { to: "go" } }) +
    write("D-noselect", { selected: null, outcome: { to: "go" } }) +
    write("D-nooutcome", { selected: "approve", outcome: null }));
  const resolve = (id) => resolveRaiseDecision(track, id, { runCli: () => null });
  assert.deepEqual(resolve("D-ok"), { ...raise, via: "file" });
  assert.equal(resolve("D-wrong"), null);
  assert.equal(resolve("D-noselect"), null);
  assert.equal(resolve("D-nooutcome"), null);
});

test("a raise PR may change only the budget, BRANCH.md and the Track reference (B3)", () => {
  const base = fixtureBudget();
  const raised = fixtureBudget({ raise: [{ decision: "D1", node: "core", oldCap: 1000, newCap: 1001 }], raiseHistory: ["D1"] });
  raised.nodes.find((n) => n.id === "core").cap = 1001;
  assert.deepEqual(raisedCaps(raised, base), [{ id: "core", oldCap: 1000, newCap: 1001 }]);
  assert.deepEqual(checkRaiseScope(raised, base, ["size-budget.json"]), []);
  assert.deepEqual(checkRaiseScope(raised, base, ["size-budget.json", "BRANCH.md", ".track/events.jsonl"]), []);
  assert.match(checkRaiseScope(raised, base, ["size-budget.json", "tools/size-gate.mjs"]).map((p) => p.fail).join(), /may change only size-budget.json/);
  assert.deepEqual(checkRaiseScope(base, base, ["tools/size-gate.mjs"]), []);
  assert.match(checkRaiseScope(raised, base, null).map((p) => p.fail).join(), /changed files unknown/);
  assert.equal(discoverChangedFiles(join(TMP, "no-such-dir"), join(TMP, "no-such-dir")), null);
});

test("the CLI enforces the raise-PR scope (B3)", (t) => {
  const dir = join(TMP, "cli-scope");
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(join(dir, "js"), { recursive: true });
  mkdirSync(join(dir, "kernel", "src"), { recursive: true });
  const eager = Buffer.from("x".repeat(100));
  const core = tinyWasm([["a", 2]]);
  writeFileSync(join(dir, "js", "eager.js"), eager);
  writeFileSync(join(dir, "js", "core.wasm"), core);
  writeFileSync(join(dir, "kernel", "src", "a.rs"), "fn f() {}\n");
  writeFileSync(join(dir, "named.wasm"), tinyWasm([["a", 2]]));
  const budget = fixtureBudget({ raise: [{ decision: "D1", node: "core", oldCap: 1, newCap: 1000 }], raiseHistory: ["D1"] });
  budget.nodes.find((n) => n.id === "eager").cap = gzipSync(eager, { level: 9 }).length;
  budget.nodes.find((n) => n.id === "lazy").cap = gzipSync(eager, { level: 9 }).length;
  budget.nodes.find((n) => n.id === "core").cap = 1000;
  budget.familiesNode.cap = budget.families.reduce((s, f) => s + f.cap, 0);
  const capById = new Map([...budget.nodes.map((n) => [n.id, n.cap]), ["families", budget.familiesNode.cap], ...budget.families.map((f) => [f.id, f.cap])]);
  for (const n of budget.nodes.filter((n) => n.derived)) {
    n.cap = n.derived.reduce((s, id) => s + (capById.get(id) ?? 0), 0);
    capById.set(n.id, n.cap);
  }
  budget.rules = { r1: { ceiling: 0 }, r3: { ceiling: 0 }, r5: { ceiling: 0 }, r6: { ceiling: 0 }, r10: { ceiling: 0 }, r4: { ceiling: 0 } };
  writeFileSync(join(dir, "size-budget.json"), JSON.stringify(budget));
  const base = join(TMP, "cli-scope-base");
  rmSync(base, { recursive: true, force: true });
  mkdirSync(join(base, "tools"), { recursive: true });
  mkdirSync(join(base, ".track"), { recursive: true });
  const baseBudget = fixtureBudget();
  baseBudget.nodes.find((n) => n.id === "core").cap = 1;
  mkdirSync(join(base, "js"), { recursive: true });
  writeFileSync(join(base, "size-budget.json"), JSON.stringify(baseBudget));
  writeFileSync(join(base, "tools", "size-gate.mjs"), "// base judge\n");
  writeFileSync(join(base, "tools", "wasm-sections.mjs"), "// base parser\n");
  writeFileSync(join(base, "js", "eager.js"), eager);
  writeFileSync(join(base, "js", "core.wasm"), core);
  const approve = { node: "core", oldCap: 1, newCap: 1000 };
  writeFileSync(join(base, ".track", "events.jsonl"),
    JSON.stringify({ aggregate: "decision", aggregateId: "D1", by: "human:owner", type: "decision.created", payload: { accountable: "owner", sizeRaise: approve, dossier: { options: [{ id: "approve", sizeRaise: approve }, { id: "reject" }] } } }) + "\n" +
    JSON.stringify({ aggregate: "decision", aggregateId: "D1", by: "human:owner", type: "decision.option-selected", payload: { optionId: "approve", sizeRaise: approve } }) + "\n" +
    JSON.stringify({ aggregate: "decision", aggregateId: "D1", by: "human:owner", type: "decision.outcome", payload: { to: "go" } }) + "\n");
  t.after(() => { rmSync(dir, { recursive: true, force: true }); rmSync(base, { recursive: true, force: true }); });
  const run = (...extra) => spawnSync("node", [join(ROOT, "tools", "size-gate.mjs"), "--base-root", base, "--pr-root", dir, "--budget", join(dir, "size-budget.json"), "--named", join(dir, "named.wasm"), ...extra], { encoding: "utf8" });
  const wide = run("--changed", "size-budget.json,tools/size-gate.mjs");
  assert.notEqual(wide.status, 0);
  assert.match(wide.stdout, /may change only size-budget.json/);
  const narrow = run("--changed", "size-budget.json");
  assert.ok(!narrow.stdout.includes("may change only size-budget.json"), narrow.stdout);
  assert.match(narrow.stdout, /raise decisions resolved via file/);
});

test("the track CLI resolves raises in the base checkout, never the PR tree", () => {
  let seen = null;
  resolveRaiseDecision(join("base-root", ".track"), "D-1", { runCli: (id, cwd) => { seen = { id, cwd }; return null; } });
  assert.deepEqual(seen, { id: "D-1", cwd: "base-root" });
  assert.equal(gate.defaultRunCli("D-1", undefined), null);
});

test("ceilings must be finite non-negative integers or the gate fails closed", () => {
  const bad = fixtureBudget();
  bad.rules.r1.ceiling = "many";
  assert.match(validateCeilings(bad).join(), /r1\.ceiling/);
  const frac = fixtureBudget();
  frac.rules.r6.maxBytes = 1.5;
  assert.match(validateCeilings(frac).join(), /maxBytes/);
  assert.throws(() => ruleCounts(tinyWasm([["big", 6001]]), { maxBytes: 1.5 }), /finite non-negative/);
  assert.equal(ruleCounts(tinyWasm([["big", 6001]]), { maxBytes: 6000, exceptions: ["big"] }).r6, 0);
  const prim = fixtureBudget();
  prim.rules.r1 = 49;
  assert.match(validateCeilings(prim).join(), /rules\.r1 must be an object/);
  const arr = fixtureBudget();
  arr.rules.r1 = [];
  assert.match(validateCeilings(arr).join(), /rules\.r1 must be an object/);
});

test("the named-core recipe wins over ambient RUSTFLAGS", () => {
  const f = namedCoreFlags("/work", "-C opt-level=3");
  assert.ok(f.startsWith("-C opt-level=3 "));
  assert.ok(f.indexOf("-C opt-level=3") < f.indexOf("-C strip=none"));
  assert.ok(f.endsWith("-C strip=none"));
  assert.ok(f.includes("--remap-path-prefix=/work=."));
  assert.ok(namedCoreFlags("/work", undefined).startsWith("-C link-self-contained=no"));
});

test("compareBase fails closed on a missing base artefact and grants cap headroom", (t) => {
  const root = fixtureRoot(t, {});
  const pr = join(root, "pr"), emptyBase = join(root, "empty");
  mkdirSync(join(pr, "js"), { recursive: true });
  mkdirSync(emptyBase, { recursive: true });
  writeFileSync(join(pr, "js", "eager.js"), Buffer.from("x".repeat(100)));
  writeFileSync(join(pr, "js", "core.wasm"), tinyWasm([["a", 2]]));
  const m = evalBudget(fixtureBudget(), pr);
  assert.match(compareBase(m, emptyBase, fixtureBudget(), fixtureBudget(), []).problems.map((p) => p.fail).join(), /base build is missing/);
  const grown = fixtureBudget();
  grown.nodes.find((n) => n.id === "eager").cap = 100000;
  assert.equal(compareBase(evalBudget(grown, pr), pr, grown, grown, []).problems.length, 0);
});

test("compareBase fails growth below the cap without a backing decision", (t) => {
  const root = fixtureRoot(t, {});
  const baseDir = join(root, "base"), prDir = join(root, "pr");
  const rnd = (n) => { const b = Buffer.alloc(n); let x = 7; for (let i = 0; i < n; i++) { x = (x * 1103515245 + 12345) & 0x7fffffff; b[i] = x % 251; } return b; };
  const baseEager = rnd(1000), grownEager = rnd(2000);
  const core = tinyWasm([["a", 2]]);
  mkdirSync(join(baseDir, "js"), { recursive: true });
  mkdirSync(join(prDir, "js"), { recursive: true });
  writeFileSync(join(baseDir, "js", "eager.js"), baseEager);
  writeFileSync(join(baseDir, "js", "core.wasm"), core);
  writeFileSync(join(prDir, "js", "eager.js"), grownEager);
  writeFileSync(join(prDir, "js", "core.wasm"), core);
  const baseGz = gzipSync(baseEager, { level: 9 }).length;
  const grownGz = gzipSync(grownEager, { level: 9 }).length;
  assert.ok(grownGz > baseGz);
  const tight = fixtureBudget();
  tight.nodes.find((n) => n.id === "eager").cap = baseGz;
  const tightMeasured = evalBudget(tight, prDir);
  assert.equal(tightMeasured.rows.find((r) => r.id === "eager").status, "breach");
  assert.match(compareBase(tightMeasured, baseDir, tight, tight, []).problems.map((p) => p.fail).join(), /eager: \d+ B gz exceeds the base CI build/);
  // With a backing raise (the leaf plus its implied derived ancestors), the
  // same growth passes.
  assert.equal(compareBase(evalBudget(tight, prDir), baseDir, tight, tight, ["eager", "lazy", "js-graph", "p-total", "p-cold"]).problems.length, 0);
  // Growth into headroom a merged raise left open on the base passes.
  const headroom = fixtureBudget();
  for (const n of headroom.nodes) if (n.id !== "reserve") n.cap = 1000000;
  headroom.familiesNode.cap = 1000000;
  assert.equal(compareBase(evalBudget(headroom, prDir), baseDir, headroom, headroom, []).problems.length, 0);
});

test("ratchet does not demand immediate filling of merged-raise headroom", () => {
  const msg = "core: 1000 B gz is more than 0.5% under cap 2000 B; lower the cap in this PR";
  const measured = { rows: [{ id: "core", gz: 1000, cap: 2000 }], ratchets: [msg] };
  const baseRows = new Map([["core", { id: "core", gz: 1000, cap: 2000 }]]);
  assert.deepEqual(ratchetFails(measured, baseRows, new Set()), []);
  const shrunk = { rows: [{ id: "core", gz: 900, cap: 2000 }], ratchets: [msg] };
  assert.match(ratchetFails(shrunk, baseRows, new Set()).join(), /ratchet due: core:/);
  const tightBase = new Map([["core", { id: "core", gz: 1000, cap: 1000 }]]);
  const tight = { rows: [{ id: "core", gz: 990, cap: 1000 }], ratchets: ["core: 990 B gz is more than 0.5% under cap 1000 B; lower the cap in this PR"] };
  assert.match(ratchetFails(tight, tightBase, new Set()).join(), /ratchet due: core:/);
  assert.deepEqual(ratchetFails(measured, baseRows, new Set(["core"])), []);
});

test("a merged raise record left in the budget does not fail later PRs", () => {
  const base = fixtureBudget({ raiseHistory: ["D1"] });
  base.nodes.find((n) => n.id === "core").cap = 1010;
  const pr = fixtureBudget({ raise: [{ decision: "D1", node: "core", oldCap: 1000, newCap: 1010 }], raiseHistory: ["D1"] });
  pr.nodes.find((n) => n.id === "core").cap = 1010;
  assert.deepEqual(checkRaise(pr, base, () => null).problems, []);
  assert.deepEqual(checkRaiseScope(pr, base, ["kernel/src/x.rs"]), []);
  // A fresh record still fails without a matching cap increase.
  assert.match(checkRaise(fixtureBudget({ raise: [{ decision: "DX", node: "core", oldCap: 1000, newCap: 1001 }] }), fixtureBudget(), () => null).problems.map((p) => p.fail).join(), /matches no cap increase/);
});

test("shipping an unbuilt family ratchets its cap without a raise", () => {
  const base = fixtureBudget();
  const pr = fixtureBudget();
  pr.families[0].files = ["dist/js/fs.wasm"];
  delete pr.families[0].unbuilt;
  pr.families[0].cap = 6000;
  assert.deepEqual(checkStructure(pr, base, []), []);
});

test("structure pins unbuilt, ids, dist/ prefix, claimed files and merged bytes", () => {
  const base = fixtureBudget();
  const dup = fixtureBudget();
  dup.nodes.push({ id: "core", files: ["js/core.wasm"], cap: 1 });
  assert.match(checkStructure(dup, base, []).map((p) => p.fail).join(), /node core duplicated/);
  const dupF = fixtureBudget();
  dupF.families.push({ id: "fs", cap: 1, files: [], unbuilt: true, names: [], merged: [] });
  assert.match(checkStructure(dupF, base, []).map((p) => p.fail).join(), /family fs duplicated/);
  const flip = fixtureBudget();
  flip.families[0].unbuilt = false;
  assert.match(checkStructure(flip, base, []).map((p) => p.fail).join(), /unbuilt changed/);
  const bad = fixtureBudget();
  bad.families[0].files = ["js/fs.wasm"];
  delete bad.families[0].unbuilt;
  assert.match(checkStructure(bad, base, []).map((p) => p.fail).join(), /not under dist\//);
  const stolen = fixtureBudget();
  stolen.families[0].files = ["js/eager.js"];
  delete stolen.families[0].unbuilt;
  assert.match(checkStructure(stolen, base, []).map((p) => p.fail).join(), /already counted/);
  const zero = fixtureBudget();
  zero.families[0].files = ["dist/js/fs.wasm"];
  delete zero.families[0].unbuilt;
  zero.families[0].merged = [{ name: "cat", gz: 0 }];
  assert.match(checkStructure(zero, base, []).map((p) => p.fail).join(), /positive integer/);
});

test("walkRs counts a symlink by its link name and visits each real path once", (t) => {
  const dir = fixtureRoot(t, { "kernel/src/real.inc": "fn f() { x.unwrap(); }\n", "kernel/src/real.rs": "fn g() {}\n" });
  symlinkSync(join(dir, "kernel", "src", "real.inc"), join(dir, "kernel", "src", "link.rs"));
  symlinkSync(join(dir, "kernel", "src", "real.rs"), join(dir, "kernel", "src", "link2.rs"));
  assert.equal(countPanicSites(join(dir, "kernel", "src")), 1);
});

test("structure pins namedBuild, projection, history, merged and reserve caps", () => {
  const base = { ...fixtureBudget(), namedBuild: { namedCore: "tmp/size-named/kernel.core.wasm", namedCoreBuild: "rc" }, projectionEnforced: false };
  const flipped = { ...base, projectionEnforced: true };
  assert.match(checkStructure(flipped, base, []).map((p) => p.fail).join(), /projectionEnforced/);
  const hist = fixtureBudget();
  hist.raiseHistory = [];
  assert.match(checkStructure(hist, { ...fixtureBudget(), raiseHistory: ["D1"] }, []).map((p) => p.fail).join(), /raiseHistory/);
  const merged = fixtureBudget();
  merged.families[0].merged = [{ name: "cat", gz: 0 }];
  assert.match(checkStructure(merged, fixtureBudget(), []).map((p) => p.fail).join(), /merged/);
  const lowReserve = fixtureBudget();
  lowReserve.nodes.find((n) => n.id === "reserve").cap = 0;
  assert.match(checkStructure(lowReserve, fixtureBudget(), []).map((p) => p.fail).join(), /reserve/);
  const lowUnbuilt = fixtureBudget();
  lowUnbuilt.families[0].cap = 0;
  assert.match(checkStructure(lowUnbuilt, fixtureBudget(), []).map((p) => p.fail).join(), /fs/);
});

test("decision flow: last event wins, reject clears, actor must be the owner, corrupt lines fail", (t) => {
  const track = fixtureRoot(t, {});
  const raise = { node: "core", oldCap: 1000, newCap: 1001 };
  const ev = (type, payload, by = "human:owner") => JSON.stringify({ aggregate: "decision", aggregateId: "D1", by, type, payload }) + "\n";
  const created = ev("decision.created", { accountable: "owner", sizeRaise: raise, dossier: { options: [{ id: "approve", sizeRaise: raise }, { id: "reject" }] } });
  const approve = ev("decision.option-selected", { optionId: "approve" });
  const reject = ev("decision.option-selected", { optionId: "reject" });
  const go = ev("decision.outcome", { to: "go" });
  const blocked = ev("decision.outcome", { to: "blocked" });
  const run = (lines) => { writeFileSync(join(track, "events.jsonl"), lines); return resolveRaiseDecision(track, "D1", { runCli: () => null }); };
  assert.deepEqual(run(created + approve + go + blocked), null);
  assert.deepEqual(run(created + approve + reject + go), null);
  assert.deepEqual(run(created + reject + approve + go), { ...raise, via: "file" });
  assert.deepEqual(run(created + approve + ev("decision.outcome", { to: "go" }, "human:intruder")), null);
  assert.deepEqual(run(created + ev("decision.option-selected", { optionId: "approve" }, "human:intruder") + go), null);
  assert.deepEqual(run(created + "{ not json\n" + approve + go), null);
});

test("raise flow end to end: one decision covers the leaf and its ancestors, the follow-up code PR lands within the cap", (t) => {
  const root = fixtureRoot(t, {});
  const dir = join(root, "pr"), track = join(root, ".track"), grownDir = join(root, "grown");
  mkdirSync(join(dir, "js"), { recursive: true });
  mkdirSync(track, { recursive: true });
  mkdirSync(join(grownDir, "js"), { recursive: true });
  writeFileSync(join(dir, "js", "eager.js"), Buffer.from("x".repeat(100)));
  writeFileSync(join(dir, "js", "core.wasm"), tinyWasm([["a", 2]]));
  writeFileSync(join(grownDir, "js", "eager.js"), Buffer.from("x".repeat(200)));
  writeFileSync(join(grownDir, "js", "core.wasm"), tinyWasm([["a", 2]]));
  const base = fixtureBudget();
  base.familiesNode.cap = base.families.reduce((s, f) => s + f.cap, 0);
  base.nodes.find((n) => n.id === "p-total").cap = 1500 + 1000 + 7000 + 5000;
  const pr = fixtureBudget({ raise: [{ decision: "D1", node: "core", oldCap: 1000, newCap: 1010 }], raiseHistory: ["D1"] });
  pr.nodes.find((n) => n.id === "core").cap = 1010;
  pr.familiesNode.cap = pr.families.reduce((s, f) => s + f.cap, 0);
  const capById = new Map([...pr.nodes.map((n) => [n.id, n.cap]), ["families", pr.familiesNode.cap], ...pr.families.map((f) => [f.id, f.cap])]);
  for (const n of pr.nodes.filter((n) => n.derived)) { n.cap = n.derived.reduce((s, id) => s + (capById.get(id) ?? 0), 0); capById.set(n.id, n.cap); }
  assert.deepEqual(checkIdentity(pr), []);
  assert.ok(impliedDerivedIds(pr, base).has("p-total") && impliedDerivedIds(pr, base).has("p-cold"));
  const raise = { node: "core", oldCap: 1000, newCap: 1010 };
  const ev = (type, payload) => JSON.stringify({ aggregate: "decision", aggregateId: "D1", by: "human:owner", type, payload }) + "\n";
  writeFileSync(join(track, "events.jsonl"), ev("decision.created", { accountable: "owner", sizeRaise: raise }) + ev("decision.option-selected", { optionId: "approve", sizeRaise: raise }) + ev("decision.outcome", { to: "go" }));
  const { problems, authorized } = checkRaise(pr, base, (id) => resolveRaiseDecision(track, id, { runCli: () => null }));
  assert.deepEqual(problems, []);
  assert.ok(authorized.includes("core") && authorized.includes("p-total") && authorized.includes("p-cold"));
  assert.equal(compareBase(evalBudget(pr, dir), dir, pr, base, authorized).problems.length, 0);
  assert.equal(compareBase(evalBudget(pr, grownDir), dir, pr, pr, []).problems.length, 0);
});

test("wasm parser fails closed on truncated input and groups impl methods", () => {
  assert.throws(() => parseWasm(Buffer.from([0x00, 0x61, 0x73, 0x6d])), /not a wasm binary/);
  assert.throws(() => parseWasm(tinyWasm([["a", 2]]).subarray(0, 20)), /truncated wasm/);
  assert.equal(genericKey("<crate::Foo<u8> as Bar<u16>>::method<x>"), "<crate::Foo as Bar>::method");
  assert.equal(genericKey("crate::<impl alloc::vec::Vec<u8>>::push"), "crate::<impl alloc::vec::Vec>::push");
  assert.deepEqual(ruleCounts(tinyWasm([["big", 6001]]), { maxBytes: 6000, exceptions: [] }).r6, 1);
});

test("R4 counts sources behind in-tree symlinks and fails on escaping ones", (t) => {
  const dir = fixtureRoot(t, { "kernel/src/a.rs": "fn f() { x.unwrap(); }\n", "kernel/src/sub/b.rs": "fn g() { panic!(\"p\"); }\n", "kernel/src/real.rs": "fn h() {}\n" });
  symlinkSync(join(dir, "kernel", "src", "real.rs"), join(dir, "kernel", "src", "link.rs"));
  assert.equal(countPanicSites(join(dir, "kernel", "src")), 2);
  symlinkSync("/etc/hostname", join(dir, "kernel", "src", "escape.rs"));
  assert.throws(() => countPanicSites(join(dir, "kernel", "src")), /escapes the tree/);
});
