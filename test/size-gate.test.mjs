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
import { budgetCaps, measureFile, checkIdentity, checkRaise, checkStructure, validateShape, classOf, compareBase, countPanicSites, evalBudget, freshRaises, impliedDerivedIds, loadBaseJudges, loadBudget, mergedSamples, namedCoreFlags, normalizeRaise, projection, raisedCaps, ratchetFails, resolveRaiseDecision, ruleCounts, validateCeilings } from "../tools/size-gate.mjs";
import { base62Digit, demangle, genericKey, parseWasm } from "../tools/wasm-sections.mjs";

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

const rnd = (n) => { const b = Buffer.alloc(n); let x = 7; for (let i = 0; i < n; i++) { x = (x * 1103515245 + 12345) & 0x7fffffff; b[i] = x % 251; } return b; };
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

test("genericKey ignores return arrows and strips generic argument lists", () => {
  assert.equal(genericKey("crate::Wrapper<fn(u8) -> u8>::call"), "crate::Wrapper::call");
  assert.equal(genericKey("crate::Wrapper<fn(u8) -> u16>::call"), "crate::Wrapper::call");
  // A bracket after a path segment is a generic argument list (turbofish
  // included) and is stripped with its `::`: it is not a qualified-self heading.
  assert.equal(genericKey("crate::mod::<crate::Foo<u8> as Bar<u16>>::method"), "crate::mod::method");
  assert.equal(genericKey("core::ptr::drop_in_place::<T>"), "core::ptr::drop_in_place");
  assert.equal(genericKey("crate::f::<u8>"), "crate::f");
  // Only a heading keeps its bracket, recursively stripped.
  assert.equal(genericKey("<Vec<T> as Drop>::drop"), "<Vec as Drop>::drop");
  assert.equal(genericKey("<Vec<T> as Drop>::drop::<u8>"), "<Vec as Drop>::drop");
  assert.equal(genericKey("crate::KVec<alloc::vec::Vec<u8>>"), "crate::KVec");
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
  const root = fixtureRoot(t, {});
  const track = join(root, ".track");
  mkdirSync(track, { recursive: true });
  const decision = (id, sizeRaise, outcome = { to: "go" }, selected = "approve") => JSON.stringify({ aggregate: "decision", aggregateId: id, by: "human:owner", type: "decision.created", payload: { accountable: "owner", sizeRaise, dossier: { options: [{ id: "approve", sizeRaise }, { id: "reject" }], recommendation: { optionId: "approve" } } } }) + "\n" + JSON.stringify({ aggregate: "decision", aggregateId: id, by: "human:owner", type: "decision.option-selected", payload: { optionId: selected, ...(selected === "approve" ? { sizeRaise } : {}) } }) + "\n" + JSON.stringify({ aggregate: "decision", aggregateId: id, by: "human:owner", type: "decision.outcome", payload: outcome }) + "\n";
  writeFileSync(join(track, "events.jsonl"), decision("D1", { node: "core", bytes: 1 }) + decision("D2", { node: "core", bytes: 2 }));
  const resolve = (id) => resolveRaiseDecision(track, id, { runCli: () => null });
  assert.deepEqual(resolve("D1"), { node: "core", bytes: 1, via: "file" });
  assert.equal(resolve("D0"), null);
  // A raise travels with the code that needs it: the base and PR trees differ
  // on js/core.wasm, which grows by 3 B.
  const baseDir = join(root, "base"), prDir = join(root, "pr");
  for (const d of [baseDir, prDir]) mkdirSync(join(d, "js"), { recursive: true });
  writeFileSync(join(baseDir, "js", "core.wasm"), tinyWasm([["a", 2]]));
  writeFileSync(join(prDir, "js", "core.wasm"), tinyWasm([["a", 5]]));
  const base = fixtureBudget();
  const prMeasured = (b, dir) => evalBudget(b, dir);
  const raised = (recs, hist, cap = 1001) => {
    const b = fixtureBudget({ raise: recs, raiseHistory: hist });
    b.nodes.find((n) => n.id === "core").cap = cap;
    return checkRaise(b, base, resolve, evalBudget(b, prDir), baseDir);
  };
  assert.match(raised([], []).problems.map((p) => p.fail).join(), /without an exact raise record/);
  assert.deepEqual(raised([{ decision: "D1", node: "core", bytes: 1 }], ["D1"]).problems, []);
  assert.match(raised([{ decision: "D2", node: "core", bytes: 1 }], ["D2"]).problems.map((p) => p.fail).join(), /does not resolve/);
  // Two fresh records on the same node are rejected: one raise per node.
  const two = fixtureBudget({ raise: [{ decision: "D1", node: "core", bytes: 1 }, { decision: "D2", node: "core", bytes: 1 }], raiseHistory: ["D1", "D2"] });
  two.nodes.find((n) => n.id === "core").cap = 1002;
  assert.match(checkRaise(two, base, resolve, evalBudget(two, prDir), baseDir).problems.map((p) => p.fail).join(), /carries 2 fresh records for core; a PR carries one raise per node/);
  const same = raised([{ decision: "D1", node: "core", bytes: 1 }, { decision: "D1", node: "core", bytes: 1 }], ["D1"]);
  assert.match(same.problems.map((p) => p.fail).join(), /same record twice/);
  // A NEW record reusing a decision already in the base raise history is inert:
  // it is reported as consumed and never validated (SZ §8.2 single use), so it
  // authorizes no cap change.
  const reused = fixtureBudget({ raise: [{ decision: "D1", node: "core", bytes: 1 }], raiseHistory: ["D1"] });
  const again = checkRaise(reused, { ...base, raiseHistory: ["D1"] }, resolve);
  assert.deepEqual(again.problems, []);
  assert.deepEqual(again.consumed.map((c) => c.decision), ["D1"]);
  const boot = checkRaise(fixtureBudget(), null, resolve);
  assert.equal(boot.notice.includes("initial caps"), true);
  assert.deepEqual(boot.problems, []);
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
  // A removed or null rule object fails with a message, never a TypeError.
  for (const [label, mutate] of [["removed", (b) => { delete b.rules.r3; }], ["null", (b) => { b.rules.r3 = null; }], ["false", (b) => { b.rules = false; }], ["string", (b) => { b.rules = ""; }], ["exceptions object", (b) => { b.rules.r6.exceptions = { a: 1 }; }]]) {
    const dir = make("exact");
    const b = JSON.parse(readFileSync(join(dir, "size-budget.json"), "utf8"));
    mutate(b);
    writeFileSync(join(dir, "size-budget.json"), JSON.stringify(b));
    const r = run(dir);
    assert.notEqual(r.status, 0, label);
    assert.doesNotMatch(r.stderr, /TypeError/, label);
    assert.match(r.stdout, /FAIL .*rules/, label);
  }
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
  const build = readFileSync(join(ROOT, ".github", "actions", "wasm-build", "action.yml"), "utf8");
  assert.match(yml, /uses: \.\/\.github\/actions\/wasm-build/);
  assert.match(build, /tmp\/size-base\/tools\/fetch-tools\.mjs/);
  assert.match(yml, /run: bash tools\/ci-check\.sh/);
  const driver = readFileSync(join(ROOT, "tools", "ci-check.sh"), "utf8");
  assert.match(driver, /^start_check size-gate nice -n 19 make size-prebuilt$/m);
  assert.match(makefile, /^size: build\n/m);
  assert.match(makefile, /^size size-prebuilt:/m);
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
  // Caps move with authorized raises, so the identity is checked against the
  // live budget values rather than pinned numbers.
  const capOf = (id) => budget.nodes.find((n) => n.id === id).cap;
  const js = capOf("js-graph"), total = capOf("p-total");
  assert.equal(budget.familiesNode.cap, 74500);
  assert.equal(capOf("reserve"), 5000);
  assert.equal(js + capOf("core") + 74500 + 5000, total);
  assert.deepEqual(checkIdentity(budget), []);
  const lowTotal = JSON.parse(JSON.stringify(budget));
  lowTotal.nodes.find((n) => n.id === "p-total").cap = total - 2000;
  assert.match(checkIdentity(lowTotal).map((p) => p.fail).join("\n"), new RegExp(`p-total: cap ${total - 2000} B does not equal the sum`));
  const lowFam = JSON.parse(JSON.stringify(budget));
  lowFam.familiesNode.cap = 74499;
  assert.match(checkIdentity(lowFam).map((p) => p.fail).join("\n"), /families: cap 74499 B/);
  const lowJs = JSON.parse(JSON.stringify(budget));
  lowJs.nodes.find((n) => n.id === "js-graph").cap = js - 1;
  assert.match(checkIdentity(lowJs).map((p) => p.fail).join("\n"), new RegExp(`js-graph: cap ${js - 1} B does not equal the sum`));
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
  const raise = { node: "core", bytes: 1 };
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
  const raise = { node: "core", bytes: 1 };
  const other = { node: "core", bytes: 2 };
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

test("normalizeRaise accepts a single record or an array and rejects every scalar", () => {
  assert.deepEqual(normalizeRaise({ raise: [] }), { list: [], problems: [], valid: true });
  assert.deepEqual(normalizeRaise({ raise: { decision: "D1", node: "core", bytes: 5 } }), { list: [{ decision: "D1", node: "core", bytes: 5 }], problems: [], valid: true });
  assert.deepEqual(normalizeRaise({ raise: [{ decision: "D1", node: "core", bytes: 5 }] }).list, [{ decision: "D1", node: "core", bytes: 5 }]);
  assert.deepEqual(normalizeRaise({}), { list: [], problems: [], valid: true });
  // A scalar is never a silent no-op: false, 0 and "" are bad entries, not an
  // absent raise, so the shape check sees them.
  for (const scalar of [false, 0, "", 7, "raise", true]) {
    const r = normalizeRaise({ raise: [scalar] });
    assert.equal(r.valid, false, JSON.stringify(scalar));
    assert.equal(r.list.length, 1);
    assert.equal(r.list[0].bad, true);
    assert.match(r.problems[0].fail, /raise record must be an object/, JSON.stringify(scalar));
  }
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

test("compareBase fails closed on a missing base artefact", (t) => {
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
  const lazyBuf = Buffer.from("lazy-unchanged");
  writeFileSync(join(baseDir, "js", "lazy.js"), lazyBuf);
  writeFileSync(join(prDir, "js", "lazy.js"), lazyBuf);
  const baseGz = gzipSync(baseEager, { level: 9 }).length;
  const grownGz = gzipSync(grownEager, { level: 9 }).length;
  assert.ok(grownGz > baseGz);
  const tight = fixtureBudget();
  tight.nodes.find((n) => n.id === "eager").cap = baseGz;
  tight.nodes.find((n) => n.id === "lazy").files = ["js/lazy.js"];
  tight.nodes.find((n) => n.id === "lazy").cap = gzipSync(lazyBuf, { level: 9 }).length;
  const tightMeasured = evalBudget(tight, prDir);
  assert.equal(tightMeasured.rows.find((r) => r.id === "eager").status, "breach");
  assert.match(compareBase(tightMeasured, baseDir, tight, tight, []).problems.map((p) => p.fail).join(), /eager: \d+ B gz exceeds the base CI build/);
  // With a backing raise in the same PR, growth within bytes passes.
  const growth = grownGz - baseGz;
  const raised = fixtureBudget({ raise: [{ decision: "D1", node: "eager", bytes: growth }], raiseHistory: ["D1"] });
  raised.nodes.find((n) => n.id === "eager").cap = baseGz + growth;
  raised.nodes.find((n) => n.id === "lazy").files = ["js/lazy.js"];
  raised.nodes.find((n) => n.id === "lazy").cap = gzipSync(lazyBuf, { level: 9 }).length;
  assert.equal(compareBase(evalBudget(raised, prDir), baseDir, raised, tight, ["eager", "js-graph", "p-total", "p-cold"], new Map([["eager", growth], ["js-graph", growth], ["p-total", growth], ["p-cold", growth]])).problems.length, 0);
  // Growth under the cap with no decision still fails (no headroom allowance).
  const headroom = fixtureBudget();
  for (const n of headroom.nodes) if (n.id !== "reserve") n.cap = 1000000;
  headroom.familiesNode.cap = 1000000;
  assert.match(compareBase(evalBudget(headroom, prDir), baseDir, headroom, headroom, []).problems.map((p) => p.fail).join(), /exceeds the base CI build/);
});

test("ordinary PR shrink passes no-growth", (t) => {
  const root = fixtureRoot(t, {});
  const baseDir = join(root, "base"), prDir = join(root, "pr");
  const rnd = (n) => { const b = Buffer.alloc(n); let x = 7; for (let i = 0; i < n; i++) { x = (x * 1103515245 + 12345) & 0x7fffffff; b[i] = x % 251; } return b; };
  const baseBuf = rnd(2000), prBuf = rnd(1000);
  const core = tinyWasm([["a", 2]]);
  for (const [d, b] of [[baseDir, baseBuf], [prDir, prBuf]]) {
    mkdirSync(join(d, "js"), { recursive: true });
    writeFileSync(join(d, "js", "eager.js"), b);
    writeFileSync(join(d, "js", "core.wasm"), core);
  }
  const base = fixtureBudget(), pr = fixtureBudget();
  base.nodes.find((n) => n.id === "eager").cap = 100000; pr.nodes.find((n) => n.id === "eager").cap = 100000;
  // Neither build has a families artefact, so the family is unbuilt on both
  // and no derived ancestor grows: the shrink passes.
  assert.equal(compareBase(evalBudget(pr, prDir), baseDir, pr, base, []).problems.length, 0);
});

test("ordinary PR growth with no decision fails even under the cap", (t) => {
  const root = fixtureRoot(t, {});
  const baseDir = join(root, "base"), prDir = join(root, "pr");
  const rnd = (n) => { const b = Buffer.alloc(n); let x = 7; for (let i = 0; i < n; i++) { x = (x * 1103515245 + 12345) & 0x7fffffff; b[i] = x % 251; } return b; };
  const baseBuf = rnd(1000), prBuf = rnd(2000);
  const core = tinyWasm([["a", 2]]);
  for (const [d, b] of [[baseDir, baseBuf], [prDir, prBuf]]) {
    mkdirSync(join(d, "js"), { recursive: true });
    writeFileSync(join(d, "js", "eager.js"), b);
    writeFileSync(join(d, "js", "core.wasm"), core);
  }
  const base = fixtureBudget(), pr = fixtureBudget();
  for (const n of pr.nodes) if (n.id !== "reserve") n.cap = 1000000;
  pr.familiesNode.cap = 1000000;
  assert.match(compareBase(evalBudget(pr, prDir), baseDir, base, base, []).problems.map((p) => p.fail).join(), /exceeds the base CI build/);
});

test("a raise PR with code within bytes passes", (t) => {
  const root = fixtureRoot(t, {});
  const baseDir = join(root, "base"), prDir = join(root, "pr"), track = join(root, ".track");
  const rnd = (n) => { const b = Buffer.alloc(n); let x = 7; for (let i = 0; i < n; i++) { x = (x * 1103515245 + 12345) & 0x7fffffff; b[i] = x % 251; } return b; };
  const baseBuf = rnd(1000), prBuf = rnd(1500);
  const core = tinyWasm([["a", 2]]);
  for (const [d, b] of [[baseDir, baseBuf], [prDir, prBuf]]) {
    mkdirSync(join(d, "js"), { recursive: true });
    writeFileSync(join(d, "js", "eager.js"), b);
    writeFileSync(join(d, "js", "core.wasm"), core);
  }
  mkdirSync(track, { recursive: true });
  const growth = gzipSync(prBuf, { level: 9 }).length - gzipSync(baseBuf, { level: 9 }).length;
  const base = fixtureBudget();
  base.nodes.find((n) => n.id === "eager").cap = gzipSync(baseBuf, { level: 9 }).length;
  // `eager` owns the grown file alone: the fixture's `lazy` normally shares it.
  const pr = fixtureBudget({ raise: [{ decision: "D1", node: "eager", bytes: growth }], raiseHistory: ["D1"] });
  pr.nodes.find((n) => n.id === "lazy").files = [];
  pr.nodes.find((n) => n.id === "eager").cap = gzipSync(baseBuf, { level: 9 }).length + growth;
  const raise = { node: "eager", bytes: growth };
  const ev = (type, payload) => JSON.stringify({ aggregate: "decision", aggregateId: "D1", by: "human:owner", type, payload }) + "\n";
  writeFileSync(join(track, "events.jsonl"), ev("decision.created", { accountable: "owner", sizeRaise: raise }) + ev("decision.option-selected", { optionId: "approve", sizeRaise: raise }) + ev("decision.outcome", { to: "go" }));
  const { problems, authorized, bytesById } = checkRaise(pr, base, (id) => resolveRaiseDecision(track, id, { runCli: () => null }), evalBudget(pr, prDir), baseDir);
  assert.deepEqual(problems, []);
  assert.ok(authorized.includes("eager"));
  assert.deepEqual(compareBase(evalBudget(pr, prDir), baseDir, pr, base, authorized, bytesById).problems, []);
});

test("a merged raise record is consumed: ordinary PRs pass and the gate ignores it", (t) => {
  const root = fixtureRoot(t, {});
  const track = join(root, ".track");
  mkdirSync(track, { recursive: true });
  const raise = { node: "core", bytes: 1 };
  const ev = (type, payload) => JSON.stringify({ aggregate: "decision", aggregateId: "D1", by: "human:owner", type, payload }) + "\n";
  writeFileSync(join(track, "events.jsonl"), ev("decision.created", { accountable: "owner", sizeRaise: raise }) + ev("decision.option-selected", { optionId: "approve", sizeRaise: raise }) + ev("decision.outcome", { to: "go" }));
  const baseDir = join(root, "base"), prDir = join(root, "pr");
  const core = tinyWasm([["a", 2]]);
  for (const d of [baseDir, prDir]) {
    mkdirSync(join(d, "js"), { recursive: true });
    writeFileSync(join(d, "js", "eager.js"), rnd(1000));
    writeFileSync(join(d, "js", "lazy.js"), rnd(600));
    writeFileSync(join(d, "js", "core.wasm"), core);
  }
  // The raise merged: base history carries D1 and the cap is already 1001.
  const base = fixtureBudget({ raiseHistory: ["D1"] });
  base.nodes.find((n) => n.id === "core").cap = 1001;
  // An ordinary PR keeps the record (and the history) untouched.
  const kept = fixtureBudget({ raise: [{ decision: "D1", node: "core", bytes: 1 }], raiseHistory: ["D1"] });
  kept.nodes.find((n) => n.id === "core").cap = 1001;
  const resolve = (id) => resolveRaiseDecision(track, id, { runCli: () => null });
  const keptRaise = checkRaise(kept, base, resolve);
  assert.deepEqual(keptRaise.problems, []);
  assert.deepEqual(keptRaise.consumed.map((c) => c.decision), ["D1"]);
  assert.deepEqual(keptRaise.bytesById.size, 0);
  assert.deepEqual(checkStructure(kept, base, []), []);
  assert.deepEqual(compareBase(evalBudget(kept, prDir), baseDir, kept, base, keptRaise.authorized, keptRaise.bytesById).problems, []);
  // Clearing the record needs no history edit, and the record may vanish too.
  const cleared = fixtureBudget({ raise: [], raiseHistory: ["D1"] });
  cleared.nodes.find((n) => n.id === "core").cap = 1001;
  assert.deepEqual(checkStructure(cleared, base, []), []);
  // Clearing the HISTORY that a base record relied on is a real edit and fails.
  const dropped = fixtureBudget({ raise: [], raiseHistory: [] });
  assert.match(checkStructure(dropped, base, []).map((p) => p.fail).join(), /raiseHistory cleared/);
});

test("a family shipping counts as a new node and grows its ancestors within caps", (t) => {
  const root = fixtureRoot(t, {});
  const baseDir = join(root, "base"), prDir = join(root, "pr");
  const eager = rnd(1000), lazy = rnd(600), core = tinyWasm([["a", 2]]), fs = Buffer.from("fs-family-artefact");
  for (const d of [baseDir, prDir]) {
    mkdirSync(join(d, "js"), { recursive: true });
    writeFileSync(join(d, "js", "eager.js"), eager);
    writeFileSync(join(d, "js", "lazy.js"), lazy);
    writeFileSync(join(d, "js", "core.wasm"), core);
  }
  mkdirSync(join(prDir, "dist", "js"), { recursive: true });
  writeFileSync(join(prDir, "dist", "js", "fs.wasm"), fs);
  // Caps sized so that no node is in breach and every derived ancestor that
  // carries a numeric base gz (p-total via families) has room for the growth.
  // The base keeps p-total's cap-sum identity with the 7000 B allocation.
  const base = fixtureBudget();
  base.nodes.find((n) => n.id === "lazy").files = ["js/lazy.js"];
  for (const n of base.nodes) if (["eager", "lazy"].includes(n.id)) n.cap = 2000;
  base.nodes.find((n) => n.id === "js-graph").cap = 4000;
  base.nodes.find((n) => n.id === "p-total").cap = 16308;
  base.nodes.find((n) => n.id === "p-cold").cap = 3000;
  const pr = JSON.parse(JSON.stringify(base));
  pr.families[0].files = ["dist/js/fs.wasm"];
  delete pr.families[0].unbuilt;
  // The shipping cap equals the measured gz exactly, recorded in merged.
  pr.families[0].cap = gzipSync(fs, { level: 9 }).length;
  pr.families[0].merged = [{ name: "cat", gz: gzipSync(fs, { level: 9 }).length }];
  pr.familiesNode.cap = pr.families.reduce((s, f) => s + f.cap, 0);
  const capById = new Map([...pr.nodes.map((n) => [n.id, n.cap]), ["families", pr.familiesNode.cap], ...pr.families.map((f) => [f.id, f.cap])]);
  for (const n of pr.nodes.filter((n) => n.derived)) { n.cap = n.derived.reduce((s, id) => s + (capById.get(id) ?? 0), 0); capById.set(n.id, n.cap); }
  assert.deepEqual(checkStructure(pr, base, [], evalBudget(pr, prDir)), []);
  assert.deepEqual(evalBudget(pr, prDir).failures, []);
  const baseTotal = evalBudget(base, baseDir).rows.find((r) => r.id === "p-total").gz;
  const prTotal = evalBudget(pr, prDir).rows.find((r) => r.id === "p-total").gz;
  const fam = pr.families[0].cap;
  assert.equal(pr.families[0].merged[0].gz, fam);
  const baseFam = evalBudget(base, baseDir).rows.find((r) => r.id === "fs").gz;
  assert.equal(prTotal - baseTotal, fam - baseFam);
  // A new shipping family = a new node whose cap equals the measured gz.
  assert.equal(fam, gzipSync(fs, { level: 9 }).length);
  assert.deepEqual(compareBase(evalBudget(pr, prDir), baseDir, pr, base, []).problems, []);
  // The shipping growth is never free above a cap: an ancestor cap that does
  // not absorb it fails, and the shipping allowance stays bounded by gz. The
  // PR recomputation rebuilds p-total from components, so the tampered cap is
  // set after it, exactly one byte under the grown measurement.
  const tight = JSON.parse(JSON.stringify(pr));
  tight.nodes.find((n) => n.id === "p-total").cap = evalBudget(pr, prDir).rows.find((r) => r.id === "p-total").gz - 1;
  assert.match(evalBudget(tight, prDir).failures.join("\n"), /p-total: \d+ B gz exceeds cap/);
});

test("the ratchet only reports and never fails", (t) => {
  const dir = fixtureRoot(t, { "js/eager.js": Buffer.from("x".repeat(100)), "js/core.wasm": tinyWasm([["a", 2]]) });
  const m = evalBudget(fixtureBudget(), dir);
  assert.ok(m.ratchets.length > 0);
  assert.deepEqual(ratchetFails(m, null, new Set()), []);
});

test("shipping an unbuilt family lowers its cap to measured gz exactly, allocation dropped", (t) => {
  const root = fixtureRoot(t, {});
  const base = fixtureBudget();
  const prDir = join(root, "pr");
  mkdirSync(join(prDir, "dist", "js"), { recursive: true });
  writeFileSync(join(prDir, "dist", "js", "fs.wasm"), rnd(6000));
  const ship = (cap) => {
    const b = fixtureBudget();
    b.families[0].files = ["dist/js/fs.wasm"];
    delete b.families[0].unbuilt;
    b.families[0].merged = [{ name: "cat", gz: 6000 }];
    b.families[0].cap = cap;
    return b;
  };
  const fails = (b, measured) => checkStructure(b, base, [], measured).map((p) => p.fail).join("\n");
  // SZ §8.2: the cap equals the MEASURED gz. merged[] is a declaration the PR
  // writes itself, so a 6,000 B artefact under a 7,000 B cap fails even when
  // merged[] records 6,000 B: the declaration never stands in for the bytes.
  assert.match(fails(ship(7000), { rows: [{ id: "fs", gz: 6000, status: "ok" }] }), /family fs ships at cap 7000 B but its measured gz is 6000 B/);
  assert.deepEqual(checkStructure(ship(6000), base, [], { rows: [{ id: "fs", gz: 6000, status: "ok" }] }), []);
  // Without measured rows the ship cannot be judged at all.
  assert.match(fails(ship(6000)), /family fs ships without a measured gz/);
  assert.match(fails(ship(6000), { rows: [{ id: "fs", gz: 0, status: "missing" }] }), /not measured \(missing\)/);
  // Against the PR tree, the cap must equal the bytes actually on disk.
  const gz = evalBudget({ ...fixtureBudget(), families: [{ ...fixtureBudget().families[0], files: ["dist/js/fs.wasm"], unbuilt: false }] }, prDir).rows.find((r) => r.id === "fs").gz;
  assert.ok(gz > 0 && gz !== 6000);
  assert.match(checkStructure(ship(6000), base, [], { rows: [{ id: "fs", gz, status: "ok" }] }).map((p) => p.fail).join(), /ships at cap 6000 B/);
  assert.deepEqual(checkStructure(ship(gz), base, [], { rows: [{ id: "fs", gz, status: "ok" }] }), []);
  // A recorded merged[] gz is the measurement the gate made, never one the PR
  // picks: the same bytes recorded as 1 B or as 7000 B are structure errors.
  // The family already ships on the base, so only the record can be at fault.
  const shipped = JSON.parse(JSON.stringify(base));
  shipped.families[0] = { id: "fs", cap: gz, files: ["dist/js/fs.wasm"], names: ["cat", "ls"], merged: [{ name: "cat", gz }] };
  for (const wrong of [1, 7000]) {
    const b = ship(gz);
    b.families[0].merged = [{ name: "cat", gz: wrong }];
    const rows = mergedSamples(b, null, prDir);
    assert.deepEqual(rows.map((e) => e.measured), [gz]);
    const shippedFails = checkStructure(b, shipped, [], { rows: [{ id: "fs", gz, status: "ok" }], merged: rows }).map((p) => p.fail).join("\n");
    assert.match(shippedFails, new RegExp(`family fs records ${wrong} B gz for cat but the measured gz is ${gz} B`));
  }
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

test("decision flow: last outcome wins, one selection only, actor must be the owner, corrupt lines fail", (t) => {
  const track = fixtureRoot(t, {});
  const raise = { node: "core", bytes: 1 };
  const ev = (type, payload, by = "human:owner") => JSON.stringify({ aggregate: "decision", aggregateId: "D1", by, type, payload }) + "\n";
  const created = ev("decision.created", { accountable: "owner", sizeRaise: raise, dossier: { options: [{ id: "approve", sizeRaise: raise }, { id: "reject" }] } });
  const approve = ev("decision.option-selected", { optionId: "approve" });
  const reject = ev("decision.option-selected", { optionId: "reject" });
  const go = ev("decision.outcome", { to: "go" });
  const blocked = ev("decision.outcome", { to: "blocked" });
  const run = (lines) => { writeFileSync(join(track, "events.jsonl"), lines); return resolveRaiseDecision(track, "D1", { runCli: () => null }); };
  assert.deepEqual(run(created + approve + go + blocked), null);
  assert.deepEqual(run(created + approve + reject + go), null);
  assert.deepEqual(run(created + reject + approve + go), null);
  assert.deepEqual(run(created + approve + go), { ...raise, via: "file" });
  assert.deepEqual(run(created + approve + ev("decision.outcome", { to: "go" }, "human:intruder")), null);
  assert.deepEqual(run(created + ev("decision.option-selected", { optionId: "approve" }, "human:intruder") + go), null);
  assert.deepEqual(run(created + "{ not json\n" + approve + go), null);
});

// Events as `track decision new` + `track decision select` write them (PR #426):
// the raise sits only in the selected dossier option. Each refusal test below
// changes one thing from this resolving baseline.
const CORE = { node: "core", bytes: 2560 };
const HUMAN = "human:owner@example.org";
const trackEvent = (type, payload, over = {}) => ({ aggregate: "decision", aggregateId: "D1", by: HUMAN, type, payload, prov: { auth: "local-user", proposed: false, transport: "cli" }, ...over });
const createdEvent = ({ raise = CORE, root, options, accountable = "owner", ...over } = {}) => trackEvent("decision.created", {
  accountable, decisionKind: "commitment",
  dossier: { options: options ?? [{ id: "approve", sizeRaise: raise }, { id: "reject" }], recommendation: { optionId: "approve" } },
  ...(root === undefined ? {} : { sizeRaise: root }),
}, over);
const selectEvent = (optionId = "approve", { sizeRaise, ...over } = {}) => trackEvent("decision.option-selected", { optionId, ...(sizeRaise === undefined ? {} : { sizeRaise }) }, over);
const outcomeEvent = (to = "go", over = {}) => trackEvent("decision.outcome", { to }, over);
// Both read paths (base file, CLI output) must agree on every case.
const resolveBoth = (t, events) => {
  const track = fixtureRoot(t, {});
  writeFileSync(join(track, "events.jsonl"), events.map((e) => JSON.stringify(e)).join("\n") + "\n");
  const file = resolveRaiseDecision(track, "D1", { runCli: () => null });
  const cli = resolveRaiseDecision(track, "D1", { runCli: () => JSON.stringify({ events }) });
  assert.deepEqual(cli && { ...cli, via: "file" }, file);
  return file;
};
const refuses = (name, cases) => test(`raise decision refused: ${name}`, (t) => {
  assert.deepEqual(resolveBoth(t, [createdEvent(), selectEvent(), outcomeEvent()]), { ...CORE, via: "file" });
  for (const [label, events] of Object.entries(cases)) assert.equal(resolveBoth(t, events), null, label);
});

test("raise decision resolves with matching root and option raises (#406 shape)", (t) => {
  const raise = { node: "core", bytes: 30208 };
  assert.deepEqual(resolveBoth(t, [createdEvent({ raise, root: raise }), selectEvent(), outcomeEvent()]), { ...raise, via: "file" });
});

test("raise decision resolves from the selected option alone (#426 shape)", (t) => {
  const numbered = trackEvent("decision.owner-numbered", { number: 27 });
  assert.deepEqual(resolveBoth(t, [createdEvent(), numbered, selectEvent(), outcomeEvent()]), { ...CORE, via: "file" });
  // A matching copy on the selection event agrees; a deferral later lifted by go resolves.
  assert.deepEqual(resolveBoth(t, [createdEvent(), selectEvent("approve", { sizeRaise: CORE }), outcomeEvent("deferred"), outcomeEvent()]), { ...CORE, via: "file" });
});

refuses("accountable is not the owner", {
  agent: [createdEvent({ accountable: "agent" }), selectEvent(), outcomeEvent()],
  missing: [createdEvent({ accountable: null }), selectEvent(), outcomeEvent()],
});
const AGENT = { by: "agent:conductor" };
refuses("a non-human actor", {
  created: [createdEvent(AGENT), selectEvent(), outcomeEvent()],
  selected: [createdEvent(), selectEvent("approve", AGENT), outcomeEvent()],
  outcome: [createdEvent(), selectEvent(), outcomeEvent("go", AGENT)],
  "all three": [createdEvent(AGENT), selectEvent("approve", AGENT), outcomeEvent("go", AGENT)],
  "no actor": [createdEvent({ by: undefined }), selectEvent("approve", { by: undefined }), outcomeEvent("go", { by: undefined })],
});
const OTHER = { by: "human:intruder" };
refuses("another human than the creator", {
  selected: [createdEvent(), selectEvent("approve", OTHER), outcomeEvent()],
  outcome: [createdEvent(), selectEvent(), outcomeEvent("go", OTHER)],
});
const PROPOSED = { prov: { auth: "local-user", proposed: true } };
refuses("a proposed event", {
  created: [createdEvent(PROPOSED), selectEvent(), outcomeEvent()],
  selected: [createdEvent(), selectEvent("approve", PROPOSED), outcomeEvent()],
  outcome: [createdEvent(), selectEvent(), outcomeEvent("go", PROPOSED)],
});
refuses("the last outcome is not go", {
  missing: [createdEvent(), selectEvent()],
  "no-go": [createdEvent(), selectEvent(), outcomeEvent("no-go")],
  deferred: [createdEvent(), selectEvent(), outcomeEvent("deferred")],
  "go then no-go": [createdEvent(), selectEvent(), outcomeEvent(), outcomeEvent("no-go")],
  "go then deferred": [createdEvent(), selectEvent(), outcomeEvent(), outcomeEvent("deferred")],
});
refuses("the root raise contradicts the selected option", {
  bytes: [createdEvent({ root: { node: "core", bytes: 2561 } }), selectEvent(), outcomeEvent()],
  node: [createdEvent({ root: { node: "fs", bytes: 2560 } }), selectEvent(), outcomeEvent()],
});
refuses("the selected option carries no raise", {
  "no root": [createdEvent({ options: [{ id: "approve" }, { id: "reject" }] }), selectEvent(), outcomeEvent()],
  "with root": [createdEvent({ root: CORE, options: [{ id: "approve" }, { id: "reject" }] }), selectEvent(), outcomeEvent()],
  "with root and selection event": [createdEvent({ root: CORE, options: [{ id: "approve" }] }), selectEvent("approve", { sizeRaise: CORE }), outcomeEvent()],
});
refuses("no selection, or an unknown option", {
  "no selection": [createdEvent(), outcomeEvent()],
  unknown: [createdEvent(), selectEvent("missing"), outcomeEvent()],
  "unknown with root": [createdEvent({ root: CORE }), selectEvent("missing", { sizeRaise: CORE }), outcomeEvent()],
  "non-string id": [createdEvent(), selectEvent(7), outcomeEvent()],
});
refuses("the selection event contradicts the option or the root", {
  "option bytes": [createdEvent(), selectEvent("approve", { sizeRaise: { node: "core", bytes: 1 } }), outcomeEvent()],
  "option node": [createdEvent(), selectEvent("approve", { sizeRaise: { node: "fs", bytes: 2560 } }), outcomeEvent()],
  "root, without options": [createdEvent({ root: CORE, options: [] }), selectEvent("approve", { sizeRaise: { node: "core", bytes: 1 } }), outcomeEvent()],
});
refuses("no dossier options and a raise missing on the root or the selection", {
  root: [createdEvent({ options: [] }), selectEvent("approve", { sizeRaise: CORE }), outcomeEvent()],
  selection: [createdEvent({ root: CORE, options: [] }), selectEvent(), outcomeEvent()],
  both: [createdEvent({ options: [] }), selectEvent(), outcomeEvent()],
});
refuses("duplicate option ids", {
  selected: [createdEvent({ options: [{ id: "approve", sizeRaise: CORE }, { id: "approve", sizeRaise: { node: "core", bytes: 9999 } }] }), selectEvent(), outcomeEvent()],
  identical: [createdEvent({ options: [{ id: "approve", sizeRaise: CORE }, { id: "approve", sizeRaise: CORE }] }), selectEvent(), outcomeEvent()],
});
refuses("more than one selection", {
  "approve then reject": [createdEvent(), selectEvent(), selectEvent("reject"), outcomeEvent()],
  "reject then approve": [createdEvent(), selectEvent("reject"), selectEvent(), outcomeEvent()],
  "same option twice": [createdEvent(), selectEvent(), selectEvent(), outcomeEvent()],
  "conflicting raises": [createdEvent(), selectEvent("approve", { sizeRaise: CORE }), selectEvent("approve", { sizeRaise: { node: "core", bytes: 1 } }), outcomeEvent()],
});
refuses("a second creation, whoever writes it", {
  "same human": [createdEvent(), createdEvent({ raise: { node: "core", bytes: 9999 } }), selectEvent(), outcomeEvent()],
  "other human": [createdEvent(), createdEvent({ raise: { node: "core", bytes: 9999 }, ...OTHER }), selectEvent("approve", OTHER), outcomeEvent("go", OTHER)],
  "after go": [createdEvent(), selectEvent(), outcomeEvent(), createdEvent({ raise: { node: "core", bytes: 9999 } })],
  "agent first": [createdEvent(AGENT), createdEvent(), selectEvent(), outcomeEvent()],
});
const revised = trackEvent("dossier.revised", { dossier: { options: [{ id: "approve", sizeRaise: { node: "core", bytes: 1 } }, { id: "reject" }] } });
refuses("the dossier was revised after creation", {
  "before the selection": [createdEvent(), revised, selectEvent(), outcomeEvent()],
  "after go": [createdEvent(), selectEvent(), outcomeEvent(), revised],
});
const BAD_RAISES = { zero: { node: "core", bytes: 0 }, negative: { node: "core", bytes: -1 }, fraction: { node: "core", bytes: 1.5 }, string: { node: "core", bytes: "2560" }, "no bytes": { node: "core" }, "no node": { bytes: 2560 }, "empty node": { node: "", bytes: 2560 }, null: null, array: ["core", 2560] };
refuses("a malformed raise", Object.fromEntries(Object.entries(BAD_RAISES).flatMap(([k, bad]) => [
  [`${k} on the option`, [createdEvent({ raise: bad }), selectEvent(), outcomeEvent()]],
  [`${k} on the option and the root`, [createdEvent({ raise: bad, root: bad }), selectEvent(), outcomeEvent()]],
  [`${k} on the root only`, [createdEvent({ root: bad }), selectEvent(), outcomeEvent()]],
  [`${k} on the selection event`, [createdEvent(), selectEvent("approve", { sizeRaise: bad }), outcomeEvent()]],
])));
refuses("reject selected while approve carries the raise", {
  "no root": [createdEvent(), selectEvent("reject"), outcomeEvent()],
  "with root": [createdEvent({ root: CORE }), selectEvent("reject"), outcomeEvent()],
  "raise smuggled on the selection event": [createdEvent({ root: CORE }), selectEvent("reject", { sizeRaise: CORE }), outcomeEvent()],
});

test("stripGenerics strips associated-type projections inside generic args", () => {
  assert.equal(genericKey("crate::KVec<<T as Trait>::Item>"), "crate::KVec");
  assert.equal(genericKey("crate::Wrapper<<T as Trait>::Item, u8>"), "crate::Wrapper");
  assert.equal(genericKey("<T as Trait>::Item"), "<T as Trait>::Item");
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

test("stripGenerics keeps only qualified-self headings and keys turbofish as legacy", () => {
  // A bracket after a path segment is a generic argument list, turbofish too.
  assert.equal(genericKey("core::ptr::drop_in_place::<T>"), "core::ptr::drop_in_place");
  assert.equal(genericKey("crate::f::<u8>"), "crate::f");
  assert.equal(genericKey("crate::f<u8>"), "crate::f");
  // At the start of a path the bracket is a qualified self: kept, and its
  // arguments stripped recursively.
  assert.equal(genericKey("<Vec<T> as Drop>::drop"), "<Vec as Drop>::drop");
  assert.equal(genericKey("<alloc::vec::Vec<u8>>::push"), "<alloc::vec::Vec>::push");
  // Every concrete instantiation of one generic maps to one R1 key.
  const keys = new Set(["crate::f::<u8>", "crate::f::<u64>"].map(genericKey));
  assert.equal(keys.size, 1);
  assert.ok(keys.has("crate::f"));
  // The turbofish and the legacy list of one call produce the same key.
  for (const [fish, legacy] of [["crate::KVec::<alloc::vec::Vec<u8>>::push", "crate::KVec<alloc::vec::Vec<u8>>::push"], ["m::S::<u8>::f", "m::S<u8>::f"], ["crate::f::<<T as Trait>::Item>", "crate::f<<T as Trait>::Item>"]]) {
    assert.equal(genericKey(fish), genericKey(legacy), `${fish} vs ${legacy}`);
  }
});

test("stripGenerics is linear: a 200-element nested generic tuple stays under 50 ms", () => {
  // Both shapes that used to backtrack: one deep nest and one wide list of
  // nested tuples, 200 elements each.
  const deep = `crate::f::<${"Option<".repeat(200)}u8${">".repeat(200)}>`;
  const wide = `crate::g::<${Array.from({ length: 200 }, (_, i) => `(Option<u8>, Result<u${i % 32}, ()>)`).join(", ")}>`;
  const t0 = performance.now();
  assert.equal(genericKey(deep), "crate::f");
  assert.equal(genericKey(wide), "crate::g");
  const elapsed = performance.now() - t0;
  assert.ok(elapsed < 50, `stripGenerics took ${elapsed.toFixed(1)} ms for 200-element generic tuples`);
});

test("genericKey keeps the module path of an inherent impl", () => {
  // An inherent-impl heading keeps the module owning the impl, so unrelated
  // `a::Impl::m` and `b::Impl::m` never collapse into one R1 key.
  assert.equal(genericKey("a::<impl a::Impl<u8>>::m"), "a::<impl a::Impl>::m");
  assert.equal(genericKey("b::<impl b::Impl<u16>>::m"), "b::<impl b::Impl>::m");
  const keys = new Set(["a::<impl a::Impl<u8>>::m", "b::<impl b::Impl<u16>>::m"].map(genericKey));
  assert.equal(keys.size, 2);
  // One impl and its instances still group under a single key.
  assert.equal(new Set(["a::<impl a::Impl<u8>>::m", "a::<impl a::Impl<u16>>::m"].map(genericKey)).size, 1);
});

test("raise bytes propagate up the budget DAG, not through net cap deltas", (t) => {
  const root = fixtureRoot(t, {});
  const track = join(root, ".track");
  mkdirSync(track, { recursive: true });
  // A raise travels with the code that needs it: `eager` grows in the PR.
  const baseDir = join(root, "base"), prDir = join(root, "pr");
  for (const [d, buf] of [[baseDir, rnd(1000)], [prDir, rnd(1500)]]) {
    mkdirSync(join(d, "js"), { recursive: true });
    writeFileSync(join(d, "js", "eager.js"), buf);
  }
  const ev = (type, payload) => JSON.stringify({ aggregate: "decision", aggregateId: "D1", by: "human:owner", type, payload }) + "\n";
  const raise = { node: "eager", bytes: 500 };
  writeFileSync(join(track, "events.jsonl"), ev("decision.created", { accountable: "owner", sizeRaise: raise }) + ev("decision.option-selected", { optionId: "approve", sizeRaise: raise }) + ev("decision.outcome", { to: "go" }));
  const base = fixtureBudget();
  const pr = fixtureBudget({ raise: [{ decision: "D1", node: "eager", bytes: 500 }], raiseHistory: ["D1"] });
  pr.nodes.find((n) => n.id === "eager").cap = 1500;
  // A ratchet lowering on a sibling leaf drags js-graph and p-total below base
  // even though the raised bytes flow up: no net-delta arithmetic is applied.
  pr.nodes.find((n) => n.id === "lazy").cap = 400;
  pr.nodes.find((n) => n.id === "js-graph").cap = 1900;
  pr.nodes.find((n) => n.id === "p-cold").cap = 2500;
  pr.nodes.find((n) => n.id === "p-total").cap = 82400;
  const { problems, authorized, bytesById } = checkRaise(pr, base, (id) => resolveRaiseDecision(track, id, { runCli: () => null }), evalBudget(pr, prDir), baseDir);
  assert.deepEqual(problems, []);
  for (const id of ["eager", "js-graph", "p-cold", "p-total"]) {
    assert.ok(authorized.includes(id), `${id} authorized`);
    assert.equal(bytesById.get(id), 500, `${id} carries the raised bytes`);
  }
  assert.ok(!authorized.includes("lazy"));
  // An ancestor that rises more than the bytes raised below it fails.
  const greedy = fixtureBudget({ raise: [{ decision: "D1", node: "eager", bytes: 500 }], raiseHistory: ["D1"] });
  greedy.nodes.find((n) => n.id === "eager").cap = 1500;
  greedy.nodes.find((n) => n.id === "js-graph").cap = 2100;
  greedy.nodes.find((n) => n.id === "p-cold").cap = 2500;
  assert.match(checkRaise(greedy, base, (id) => resolveRaiseDecision(track, id, { runCli: () => null }), evalBudget(greedy, prDir), baseDir).problems.map((p) => p.fail).join(), /js-graph: cap rose 600 B over the base, above the 500 B raised below it/);
});

test("structure rejects a non-array merged list and duplicate names", () => {
  const base = fixtureBudget();
  const badMerged = fixtureBudget();
  badMerged.families[0].merged = { cat: 10 };
  assert.match(checkStructure(badMerged, base, []).map((p) => p.fail).join(), /merged must be an array/);
  const twice = fixtureBudget();
  twice.families[0].names = ["cat", "ls", "cat"];
  assert.match(checkStructure(twice, base, []).map((p) => p.fail).join(), /family fs names cat twice/);
  const across = fixtureBudget();
  across.families.push({ id: "txa", cap: 100, files: [], unbuilt: true, names: ["ls", "wc"], merged: [] });
  assert.match(checkStructure(across, base, []).map((p) => p.fail).join(), /family txa names ls already listed by family fs/);
  // The real budget never collides: one name, one family.
  const real = loadBudget(join(ROOT, "size-budget.json"));
  assert.deepEqual(checkStructure(real, real, []), []);
});

// A base/PR pair where `core` really grows (a raise travels with the code that
// needs it) and D1 resolves from a base owner decision on `core`.
function growingCore(t) {
  const root = fixtureRoot(t, {});
  const track = join(root, ".track");
  mkdirSync(track, { recursive: true });
  const baseDir = join(root, "base"), prDir = join(root, "pr");
  for (const d of [baseDir, prDir]) mkdirSync(join(d, "js"), { recursive: true });
  writeFileSync(join(baseDir, "js", "core.wasm"), tinyWasm([["a", 2]]));
  writeFileSync(join(prDir, "js", "core.wasm"), tinyWasm([["a", 40]]));
  const raise = { node: "core", bytes: 1 };
  const ev = (type, payload) => JSON.stringify({ aggregate: "decision", aggregateId: "D1", by: "human:owner", type, payload }) + "\n";
  writeFileSync(join(track, "events.jsonl"), ev("decision.created", { accountable: "owner", sizeRaise: raise }) + ev("decision.option-selected", { optionId: "approve", sizeRaise: raise }) + ev("decision.outcome", { to: "go" }));
  const resolve = (id) => resolveRaiseDecision(track, id, { runCli: () => null });
  return { baseDir, prDir, resolve };
}

test("a consumed raise never blocks a fresh raise on the same node", (t) => {
  const { baseDir, prDir, resolve } = growingCore(t);
  // The base history already consumed D0 on `core`; it stays in the record list
  // but must not stop D1 from raising `core` again.
  const base = fixtureBudget({ raiseHistory: ["D0"] });
  base.nodes.find((n) => n.id === "core").cap = 1001;
  const pr = fixtureBudget({ raise: [{ decision: "D0", node: "core", bytes: 1 }, { decision: "D1", node: "core", bytes: 1 }], raiseHistory: ["D0", "D1"] });
  pr.nodes.find((n) => n.id === "core").cap = 1002;
  const r = checkRaise(pr, base, resolve, evalBudget(pr, prDir), baseDir);
  assert.deepEqual(r.problems, []);
  assert.deepEqual(r.consumed.map((c) => c.decision), ["D0"]);
  assert.ok(r.authorized.includes("core"));
  assert.equal(r.bytesById.get("core"), 1);
  assert.deepEqual(freshRaises(pr, base).map((x) => x.decision), ["D1"]);
});

test("one fresh raise per node: duplicates fail, distinct nodes are judged each", (t) => {
  const { baseDir, prDir, resolve } = growingCore(t);
  const base = fixtureBudget();
  const two = fixtureBudget({ raise: [{ decision: "D1", node: "core", bytes: 1 }, { decision: "D1", node: "core", bytes: 1 }], raiseHistory: ["D1"] });
  two.nodes.find((n) => n.id === "core").cap = 1002;
  assert.match(checkRaise(two, base, resolve, evalBudget(two, prDir), baseDir).problems.map((p) => p.fail).join(), /same record twice/);
  // Two fresh decisions on distinct nodes are each judged on their own merits:
  // here eager did not grow, so only that record fails.
  const split = fixtureBudget({ raise: [{ decision: "D1", node: "core", bytes: 1 }, { decision: "D2", node: "eager", bytes: 1 }], raiseHistory: ["D1", "D2"] });
  split.nodes.find((n) => n.id === "core").cap = 1001;
  split.nodes.find((n) => n.id === "eager").cap = 1001;
  assert.match(checkRaise(split, base, resolve, evalBudget(split, prDir), baseDir).problems.map((p) => p.fail).join(), /eager: decision D2 does not resolve/);
  assert.doesNotMatch(checkRaise(split, base, resolve, evalBudget(split, prDir), baseDir).problems.map((p) => p.fail).join(), /carries 2 fresh records/);
});

test("a raise on a node that did not grow fails: a raise travels with its code", (t) => {
  const { baseDir, prDir } = growingCore(t);
  const base = fixtureBudget();
  // Raise `eager` while `eager` is byte-identical in the base and PR trees.
  const same = rnd(400);
  for (const d of [baseDir, prDir]) writeFileSync(join(d, "js", "eager.js"), same);
  const pr = fixtureBudget({ raise: [{ decision: "D1", node: "eager", bytes: 1 }], raiseHistory: ["D1"] });
  pr.nodes.find((n) => n.id === "eager").cap = 1001;
  assert.match(checkRaise(pr, base, () => ({ node: "eager", bytes: 1, via: "file" }), evalBudget(pr, prDir), baseDir).problems.map((p) => p.fail).join(), /eager: raise D1 finds no growth of eager in this PR; a raise travels with the code that needs it/);
});

test("every raise entry shape is validated without a crash", (t) => {
  const { baseDir, prDir, resolve } = growingCore(t);
  const base = fixtureBudget();
  // The whole value as a scalar (no array around it) is a shape problem too.
  for (const whole of [false, 0, "", 7, "raise", true]) {
    const pr = fixtureBudget({ raise: whole, raiseHistory: ["D1"] });
    assert.match(checkRaise(pr, base, resolve, evalBudget(pr, prDir), baseDir).problems.map((p) => p.fail).join(), /raise record must be an object carrying a non-empty string decision/, JSON.stringify(whole));
    assert.match(checkStructure(pr, base, [], evalBudget(pr, prDir)).map((p) => p.fail).join(), /raise record must be an object/, JSON.stringify(whole));
  }
  const shapes = [null, 7, true, "raise", [], {}, { decision: 1, node: "core", bytes: 1 }, { decision: "D1", node: 2, bytes: 1 }, { decision: "D1", node: "core", bytes: 0 }, { decision: "D1", node: "core", bytes: 1.5 }, { decision: "D1", node: "core" }];
  for (const bad of shapes) {
    const pr = fixtureBudget({ raise: [bad], raiseHistory: ["D1"] });
    pr.nodes.find((n) => n.id === "core").cap = 1001;
    const r = checkRaise(pr, base, resolve, evalBudget(pr, prDir), baseDir);
    assert.match(r.problems.map((p) => p.fail).join(), /raise record must be an object carrying a non-empty string decision, a non-empty string node and positive integer bytes/, JSON.stringify(bad));
  }
  // A malformed entry beside a valid one does not crash the valid check, and
  // checkStructure sees the same shape problem without touching r.decision.
  const mixed = fixtureBudget({ raise: [null, { decision: "D1", node: "core", bytes: 1 }], raiseHistory: ["D1"] });
  mixed.nodes.find((n) => n.id === "core").cap = 1001;
  const r = checkRaise(mixed, base, resolve, evalBudget(mixed, prDir), baseDir);
  assert.equal(r.problems.length, 1);
  assert.ok(r.problems.some((p) => /must be an object/.test(p.fail)));
  assert.match(checkStructure(mixed, base, [], evalBudget(mixed, prDir)).map((p) => p.fail).join(), /raise record must be an object/);
  // A scalar is never a silently absent raise: the whole value and an entry
  // alike fail on their shape, in checkRaise and in checkStructure.
  for (const scalar of [false, 0, "", 7, true]) {
    for (const raise of [scalar, [scalar]]) {
      const pr = fixtureBudget({ raise, raiseHistory: [] });
      pr.nodes.find((n) => n.id === "core").cap = 1001;
      assert.match(checkRaise(pr, base, resolve, evalBudget(pr, prDir), baseDir).problems.map((p) => p.fail).join(), /raise record must be an object carrying a non-empty string decision/, JSON.stringify(raise));
      assert.match(checkStructure(pr, base, [], evalBudget(pr, prDir)).map((p) => p.fail).join(), /raise record must be an object/, JSON.stringify(raise));
    }
  }
});

test("base62 decodes digits and both letter ranges; `_` is 0 and n_ is n+1", () => {
  // rustc reference: 0-9 are 0-9, a-z are 10-35, A-Z are 36-61. The uppercase
  // range is what an ASCII-fold shortcut gets wrong: `B` and `A` are 37 and 36.
  assert.equal(base62Digit("0"), 0);
  assert.equal(base62Digit("9"), 9);
  assert.equal(base62Digit("a"), 10);
  assert.equal(base62Digit("z"), 35);
  assert.equal(base62Digit("A"), 36);
  assert.equal(base62Digit("Z"), 61);
  assert.equal(base62Digit("_"), -1);
  assert.equal(base62Digit("!"), -1);
  // `BA_` is 37*62 + 36, then the terminator makes it n+1 = 2331.
  assert.equal(((base62Digit("B") * 62) + base62Digit("A")) + 1, 2331);
  // Through the demangler: a bare `_` is 0 and a number closed by `_` is n+1,
  // so the decimal constants 0, 1, 10 and 11 render identically (erased).
  const arg = (num) => demangle(`_RINvNtC3foo1fL${num}_E`).split("<")[1].split(",")[0];
  assert.equal(arg("_"), "_");
  assert.equal(arg("0_"), "_");
  assert.equal(arg("9_"), "_");
  assert.equal(arg("10_"), "_");
  // A letter digit is reported as read, so the decoder never shifts the offset.
  assert.equal(arg("BA_"), "?(BA_)");
  // Simple cases: the plain v0 path, its nested parent and the legacy form.
  assert.equal(demangle("_RNvC3foo3bar"), "foo::bar");
  assert.equal(demangle("_RNtC3foo1m"), "foo::m");
  assert.equal(demangle("_ZN3foo3barE"), "foo::bar");
});

test("a shipping family adds artefacts under a raise and updates merged[] freely", () => {
  const base = fixtureBudget();
  base.families[0] = { id: "fs", cap: 38, files: ["dist/js/fs.wasm"], names: ["cat", "ls"], merged: [{ name: "cat", gz: 38 }] };
  const grown = JSON.parse(JSON.stringify(base));
  grown.raise = [{ decision: "D1", node: "fs", bytes: 20 }];
  grown.raiseHistory = ["D1"];
  grown.families[0].cap = 58;
  grown.families[0].files = ["dist/js/fs.wasm", "dist/js/fs2.wasm"];
  grown.families[0].merged = [{ name: "cat", gz: 38 }, { name: "ls", gz: 20 }];
  const measured = { rows: [{ id: "fs", gz: 58, status: "ok" }], merged: [{ family: "fs", name: "cat", recorded: 38, measured: 38 }, { family: "fs", name: "ls", recorded: 20, measured: 20 }] };
  // An added artefact that pushes the family total past its cap is a growth: refused.
  const noRaise = JSON.parse(JSON.stringify(base));
  noRaise.families[0].files = ["dist/js/fs.wasm", "dist/js/fs2.wasm"];
  noRaise.families[0].merged = [{ name: "cat", gz: 38 }, { name: "ls", gz: 20 }];
  assert.match(checkStructure(noRaise, base, [], { rows: [{ id: "fs", gz: 58, status: "ok" }] }).map((p) => p.fail).join(), /fs adds artefacts and measures 58 B gz above its cap 38 B/);
  // With the single raise of the same PR and every entry measured, it passes.
  assert.deepEqual(checkStructure(grown, base, ["fs"], measured), []);
  // Without growth a merged[] update needs no raise at all.
  const free = JSON.parse(JSON.stringify(base));
  free.families[0].merged = [{ name: "cat", gz: 30 }, { name: "ls", gz: 8 }];
  const freeMeasured = { rows: [{ id: "fs", gz: 38, status: "ok" }], merged: [{ family: "fs", name: "cat", recorded: 30, measured: 30 }, { family: "fs", name: "ls", recorded: 8, measured: 8 }] };
  assert.deepEqual(checkStructure(free, base, [], freeMeasured), []);
  // Re-recording the same entries is not a change and stays silent.
  assert.deepEqual(checkStructure(JSON.parse(JSON.stringify(base)), base, [], null), []);
});

test("the projection counts a merged artefact at its measured gz, not the recorded one", (t) => {
  const dir = fixtureRoot(t, { "js/eager.js": Buffer.from("x"), "js/core.wasm": tinyWasm([["a", 2]]) });
  const budget = fixtureBudget();
  // No measured row of its own: the record is the only available sample.
  budget.families[0].merged = [{ name: "cat", gz: 6000 }, { name: "ls", gz: 6000 }];
  const rows = evalBudget(budget, dir).rows;
  const fixed = rows.find((r) => r.id === "js-graph").gz + rows.find((r) => r.id === "core").gz + 5000;
  assert.equal(projection(budget, { rows }).total, fixed + 12000);
  // A measured entry counts at MEASURED gz: a distorted record moves nothing.
  const samples = [{ family: "fs", name: "cat", recorded: 6000, measured: 600 }, { family: "fs", name: "ls", recorded: 6000, measured: 600 }, { family: "txa", name: "tee", recorded: 6000, measured: 600 }];
  const cls = { classes: { simple: { members: ["cat", "ls", "tee"] }, medium: { members: [] }, heavy: { members: [] } } };
  const p = projection(fixtureBudget({ budget: cls }), { rows, merged: samples });
  // Every measured sample is below the 3500 B share, so the share counts: the
  // 6,000 B the records claim never raises the class mean.
  assert.equal(p.perClass.simple.mean, 600);
  assert.equal(p.names.length, 0);
});

test("the CLI stops before the projection on a structure error and survives a null merged entry", (t) => {
  const dir = fixtureRoot(t, { "js/eager.js": Buffer.from("x".repeat(100)), "js/core.wasm": tinyWasm([["a", 2]]), "kernel/src/a.rs": "fn f() {}\n", "named.wasm": tinyWasm([["a", 2]]) });
  const base = join(TMP, "cli-null-base");
  rmSync(base, { recursive: true, force: true });
  mkdirSync(join(base, "tools"), { recursive: true });
  writeFileSync(join(base, "size-budget.json"), JSON.stringify(fixtureBudget()));
  for (const f of ["size-gate.mjs", "wasm-sections.mjs"]) writeFileSync(join(base, "tools", f), "// base judge\n");
  t.after(() => rmSync(base, { recursive: true, force: true }));
  const budget = fixtureBudget({ budget: { classes: { note: "x", simple: { members: ["cat"] }, medium: { members: ["ls"] }, heavy: { members: [] } } } });
  budget.families[0].merged = [null, { name: "cat", gz: 1 }];
  // The malformed entry is a structure error, never a crash: no projection row.
  writeFileSync(join(dir, "size-budget.json"), JSON.stringify(budget));
  const r = spawnSync("node", [join(ROOT, "tools", "size-gate.mjs"), "--base-root", base, "--pr-root", dir, "--budget", join(dir, "size-budget.json"), "--named", join(dir, "named.wasm")], { encoding: "utf8" });
  assert.match(`${r.stdout}${r.stderr}`, /FAIL structure: family fs merged entry must carry a name from its names/);
  assert.doesNotMatch(r.stdout, /projection P_total at parity/);
  assert.equal(r.status, 1);
});

// A family already shipping on the base, with one measured artefact.
const shippedFamily = () => {
  const b = fixtureBudget();
  b.families[0] = { id: "fs", cap: 38, files: ["dist/js/fs.wasm"], names: ["cat", "ls"], merged: [{ name: "cat", gz: 38 }] };
  return b;
};

test("an added artefact inside the cap needs no raise; a total above the cap does", () => {
  const base = shippedFamily();
  const split = JSON.parse(JSON.stringify(base));
  split.families[0].files = ["dist/js/fs.wasm", "dist/js/fs2.wasm"];
  split.families[0].merged = [{ name: "cat", gz: 38 }, { name: "ls", gz: 1 }];
  const samples = [{ family: "fs", name: "cat", recorded: 38, measured: 38 }, { family: "fs", name: "ls", recorded: 1, measured: 1 }];
  // Splitting one file into two keeps the family total, so no raise is due.
  assert.deepEqual(checkStructure(split, base, [], { rows: [{ id: "fs", gz: 38, status: "ok" }], merged: samples }), []);
  // The same added artefact above the cap is a growth: the single raise of the PR is due.
  const over = checkStructure(split, base, [], { rows: [{ id: "fs", gz: 58, status: "ok" }], merged: samples }).map((p) => p.fail).join("\n");
  assert.match(over, /family fs adds artefacts and measures 58 B gz above its cap 38 B/);
  // Unmeasured added artefacts are never paid by the cap alone.
  const blind = checkStructure(split, base, [], { rows: [{ id: "fs", gz: 0, status: "missing" }], merged: samples }).map((p) => p.fail).join("\n");
  assert.match(blind, /family fs adds artefacts without a measured gz \(missing\)/);
});

test("first shipping validates merged[].gz against measured bytes, like a later PR", (t) => {
  const root = fixtureRoot(t, {});
  const prDir = join(root, "pr");
  mkdirSync(join(prDir, "dist", "js"), { recursive: true });
  writeFileSync(join(prDir, "dist", "js", "fs.wasm"), rnd(6000));
  const base = fixtureBudget();
  const ship = () => {
    const b = fixtureBudget();
    b.families[0].files = ["dist/js/fs.wasm"];
    delete b.families[0].unbuilt;
    return b;
  };
  const measured = evalBudget({ ...ship(), families: [{ ...ship().families[0], cap: 0 }] }, prDir);
  const gz = measured.rows.find((r) => r.id === "fs").gz;
  const ok = ship();
  ok.families[0].cap = gz;
  ok.families[0].merged = [{ name: "cat", gz }];
  const rows = measured.rows.map((r) => (r.id === "fs" ? { ...r, cap: gz, status: "ok" } : r));
  // The cap and every merged gz agree with the bytes on disk.
  assert.deepEqual(checkStructure(ok, base, [], { ...measured, rows, merged: mergedSamples(ok, null, prDir) }), []);
  const wrong = JSON.parse(JSON.stringify(ok));
  wrong.families[0].merged = [{ name: "cat", gz: 1 }];
  assert.match(checkStructure(wrong, base, [], { ...measured, rows, merged: mergedSamples(wrong, null, prDir) }).map((p) => p.fail).join("\n"), new RegExp(`family fs records 1 B gz for cat but the measured gz is ${gz} B`));
});

test("a duplicate merged name is a structure error within and across families", () => {
  const base = shippedFamily();
  const twice = JSON.parse(JSON.stringify(base));
  twice.families[0].merged = [{ name: "cat", gz: 20 }, { name: "cat", gz: 18 }];
  assert.match(checkStructure(twice, base, []).map((p) => p.fail).join("\n"), /family fs merged names cat twice/);
  const across = JSON.parse(JSON.stringify(base));
  across.families.push({ id: "txa", cap: 100, files: [], unbuilt: true, names: ["wc"], merged: [{ name: "cat", gz: 10 }] });
  assert.match(checkStructure(across, base, []).map((p) => p.fail).join("\n"), /family txa merged name cat is already merged by family fs/);
  // One entry per name stays clean.
  assert.deepEqual(checkStructure(JSON.parse(JSON.stringify(base)), base, []), []);
});

test("first shipping rejects a merged entry with no measured artefact, like a later PR", (t) => {
  const root = fixtureRoot(t, {});
  const prDir = join(root, "pr");
  mkdirSync(join(prDir, "dist", "js"), { recursive: true });
  writeFileSync(join(prDir, "dist", "js", "fs.wasm"), rnd(6000));
  const base = fixtureBudget();
  const ship = fixtureBudget();
  ship.families[0].files = ["dist/js/fs.wasm"];
  delete ship.families[0].unbuilt;
  const measured = evalBudget({ ...ship, families: [{ ...ship.families[0], cap: 0 }] }, prDir);
  const gz = measured.rows.find((r) => r.id === "fs").gz;
  ship.families[0].cap = gz;
  // Two entries for one file: the second has no artefact, so it is never measured.
  ship.families[0].merged = [{ name: "cat", gz }, { name: "ls", gz: 5 }];
  const rows = measured.rows.map((r) => (r.id === "fs" ? { ...r, cap: gz, status: "ok" } : r));
  const fails = checkStructure(ship, base, [], { ...measured, rows, merged: mergedSamples(ship, null, prDir) }).map((p) => p.fail).join("\n");
  assert.match(fails, /family fs records 5 B gz for ls but the measured gz is undefined B/);
});

test("an added artefact already owned elsewhere fails even without a raise", () => {
  const base = shippedFamily();
  base.nodes.push({ id: "other", cap: 10, files: ["dist/js/other.wasm"] });
  const pr = JSON.parse(JSON.stringify(base));
  pr.families[0].files = ["dist/js/fs.wasm", "dist/js/other.wasm"];
  const samples = [{ family: "fs", name: "cat", recorded: 38, measured: 38 }];
  const fails = checkStructure(pr, base, [], { rows: [{ id: "fs", gz: 38, status: "ok" }], merged: samples }).map((p) => p.fail).join("\n");
  assert.match(fails, /family fs adds a file already counted elsewhere/);
});

test("null merged entries are reported, never crash the duplicate check", () => {
  const base = shippedFamily();
  const pr = JSON.parse(JSON.stringify(base));
  pr.families[0].merged = [null, null];
  const fails = checkStructure(pr, base, []).map((p) => p.fail).join("\n");
  assert.match(fails, /family fs merged entry must carry a name/);
});

test("structure survives a non-object rules container and a non-array exception list", () => {
  const base = fixtureBudget();
  base.rules = { r6: { ceiling: 1, maxBytes: 10, exceptions: ["a"] } };
  for (const rules of [false, "", [1]]) {
    const pr = JSON.parse(JSON.stringify(base));
    pr.rules = rules;
    assert.match(checkStructure(pr, base, []).map((p) => p.fail).join("\n"), /rules must be an object/);
  }
  const pr = JSON.parse(JSON.stringify(base));
  pr.rules.r6.exceptions = { a: 1 };
  assert.match(checkStructure(pr, base, []).map((p) => p.fail).join("\n"), /rule r6 exceptions changed/);
});

test("wrong container shapes fail with a message before any judge reads them", () => {
  const base = fixtureBudget();
  for (const [key, value] of [["targets", false], ["raiseHistory", {}], ["nodes", {}], ["families", [null]], ["familiesNode", []], ["classes", ""], ["rules", 0]]) {
    const pr = JSON.parse(JSON.stringify(base));
    pr[key] = value;
    const fails = checkStructure(pr, base, []).map((p) => p.fail).join("\n");
    assert.match(fails, new RegExp(`budget\\.${key}`), key);
  }
  assert.deepEqual(validateShape(base), []);
});

test("nested list fields of nodes and families are validated before any judge iterates them", () => {
  const base = fixtureBudget();
  for (const [where, field, value] of [["nodes", "files", {}], ["nodes", "files", [null]], ["nodes", "derived", {}], ["families", "names", {}], ["families", "files", [1]], ["families", "merged", {}]]) {
    const pr = JSON.parse(JSON.stringify(base));
    pr[where][0][field] = value;
    const shape = validateShape(pr).join("\n");
    assert.match(shape, new RegExp(`budget\\.${where}\\[0\\]\\.${field} must be an array`), `${where}.${field}`);
  }
  assert.deepEqual(validateShape(base), []);
});

test("the CLI reports malformed nested lists as structure errors and never crashes", (t) => {
  const dir = fixtureRoot(t, { "js/eager.js": Buffer.from("x".repeat(100)), "js/core.wasm": tinyWasm([["a", 2]]), "kernel/src/a.rs": "fn f() {}\n", "named.wasm": tinyWasm([["a", 2]]) });
  const base = join(TMP, "cli-nested-base");
  rmSync(base, { recursive: true, force: true });
  mkdirSync(join(base, "tools"), { recursive: true });
  writeFileSync(join(base, "size-budget.json"), JSON.stringify(fixtureBudget()));
  for (const f of ["size-gate.mjs", "wasm-sections.mjs"]) writeFileSync(join(base, "tools", f), "// base judge\n");
  t.after(() => rmSync(base, { recursive: true, force: true }));
  for (const [where, field, value] of [["nodes", "files", {}], ["nodes", "files", [null]], ["nodes", "derived", {}], ["families", "names", {}]]) {
    const budget = fixtureBudget();
    budget[where][0][field] = value;
    writeFileSync(join(dir, "size-budget.json"), JSON.stringify(budget));
    const r = spawnSync("node", [join(ROOT, "tools", "size-gate.mjs"), "--base-root", base, "--pr-root", dir, "--budget", join(dir, "size-budget.json"), "--named", join(dir, "named.wasm")], { encoding: "utf8" });
    const out = `${r.stdout}${r.stderr}`;
    assert.match(out, new RegExp(`budget\\.${where}\\[0\\]\\.${field} must be an array of strings`), `${where}.${field}`);
    assert.doesNotMatch(out, /TypeError|at .*size-gate\.mjs/, `${where}.${field}`);
    assert.equal(r.status, 1, `${where}.${field}`);
  }
});

test("the CLI fails closed with one FAIL line on malformed input, never a stack trace or a hang", (t) => {
  const dir = fixtureRoot(t, { "js/eager.js": Buffer.from("x".repeat(100)), "js/core.wasm": tinyWasm([["a", 2]]), "kernel/src/a.rs": "fn f() {}\n", "named.wasm": tinyWasm([["a", 2]]) });
  const base = join(TMP, "cli-closed-base");
  rmSync(base, { recursive: true, force: true });
  mkdirSync(join(base, "tools"), { recursive: true });
  writeFileSync(join(base, "size-budget.json"), JSON.stringify(fixtureBudget()));
  for (const f of ["size-gate.mjs", "wasm-sections.mjs"]) writeFileSync(join(base, "tools", f), "// base judge\n");
  t.after(() => rmSync(base, { recursive: true, force: true }));
  const cli = () => spawnSync("node", [join(ROOT, "tools", "size-gate.mjs"), "--base-root", base, "--pr-root", dir, "--budget", join(dir, "size-budget.json"), "--named", join(dir, "named.wasm")], { encoding: "utf8", timeout: 20_000 });
  const cases = [
    ["malformed JSON", () => writeFileSync(join(dir, "size-budget.json"), "{ not json"), /FAIL size gate: malformed input or internal error: SyntaxError/],
    ["deep nesting", () => writeFileSync(join(dir, "size-budget.json"), "[".repeat(200_000) + "]".repeat(200_000)), /FAIL /],
    ["a directory as an artefact, thrown deep in the pipeline", () => { mkdirSync(join(dir, "js", "adir"), { recursive: true }); const b = fixtureBudget(); b.nodes[0].files = ["js/adir"]; writeFileSync(join(dir, "size-budget.json"), JSON.stringify(b)); }, /FAIL size gate: malformed input or internal error: Error: size gate: js\/adir is not a regular file/],
    ["null class", () => { const b = fixtureBudget(); b.classes.simple = null; writeFileSync(join(dir, "size-budget.json"), JSON.stringify(b)); }, /budget\.classes\.simple must be an object with members/],
  ];
  for (const [name, setup, expected] of cases) {
    setup();
    const r = cli();
    const out = `${r.stdout}${r.stderr}`;
    assert.equal(r.error, undefined, `${name}: no hang`);
    assert.match(out, expected, name);
    assert.doesNotMatch(out, /\n\s+at .*\.mjs:\d+/, `${name}: no stack trace`);
    assert.equal(r.status, 1, name);
  }
});

test("a budget path that is not a regular file is refused before any read", (t) => {
  const dir = fixtureRoot(t, { "js/eager.js": Buffer.from("x") });
  mkdirSync(join(dir, "js", "adir"), { recursive: true });
  assert.throws(() => measureFile(dir, "js/adir"), /js\/adir is not a regular file/);
  const fifo = spawnSync("mkfifo", [join(dir, "js", "pipe")]);
  if (fifo.status === 0) assert.throws(() => measureFile(dir, "js/pipe"), /is not a regular file/);
});

test("a base budget that is not a JSON object is refused, null included", (t) => {
  for (const text of ["null", "[]", "3", "\"x\""]) {
    const pre = fixtureRoot(t, {});
    mkdirSync(join(pre, "tools"), { recursive: true });
    writeFileSync(join(pre, "size-budget.json"), text);
    writeFileSync(join(pre, "tools", "size-gate.mjs"), "x");
    writeFileSync(join(pre, "tools", "wasm-sections.mjs"), "x");
    assert.throws(() => loadBaseJudges(pre), /is not a JSON object/, text);
  }
});

test("a shipped family that drops one of several artefacts fails", () => {
  const base = shippedFamily();
  base.families[0].files = ["dist/js/fs.wasm", "dist/js/fs2.wasm"];
  const pr = JSON.parse(JSON.stringify(base));
  pr.families[0].files = ["dist/js/fs.wasm"];
  const fails = checkStructure(pr, base, [], { rows: [{ id: "fs", gz: 20, status: "ok" }], merged: [] }).map((p) => p.fail).join("\n");
  assert.match(fails, /family fs dropped shipped artefact dist\/js\/fs2\.wasm/);
  // The same drop under an authorized raise still fails: a raise covers a cap, never an unlisting.
  assert.match(checkStructure(pr, base, ["fs"], { rows: [{ id: "fs", gz: 20, status: "ok" }], merged: [] }).map((p) => p.fail).join("\n"), /dropped shipped artefact/);
});

test("every gate input refuses a FIFO before reading it", (t) => {
  const dir = fixtureRoot(t, {});
  const pipe = join(dir, "pipe");
  if (spawnSync("mkfifo", [pipe]).status !== 0) { t.skip("mkfifo unavailable"); return; }
  assert.throws(() => loadBudget(pipe), /is not a regular file/);
  assert.throws(() => gate.readRegular(pipe), /is not a regular file/);
  // The base budget path.
  const base = fixtureRoot(t, {});
  mkdirSync(join(base, "tools"), { recursive: true });
  spawnSync("mkfifo", [join(base, "size-budget.json")]);
  writeFileSync(join(base, "tools", "size-gate.mjs"), "x");
  writeFileSync(join(base, "tools", "wasm-sections.mjs"), "x");
  assert.throws(() => loadBaseJudges(base), /is not a regular file/);
  // R4 sources, directly and behind an in-tree symlink.
  const src = fixtureRoot(t, {});
  spawnSync("mkfifo", [join(src, "a.rs")]);
  assert.throws(() => countPanicSites(src), /a\.rs is not a regular file/);
  const src2 = fixtureRoot(t, {});
  spawnSync("mkfifo", [join(src2, "pipe")]);
  symlinkSync(join(src2, "pipe"), join(src2, "b.rs"));
  assert.throws(() => countPanicSites(src2), /b\.rs is not a regular file/);
  // The track log behind a raise decision reads as no decision, never as a hang.
  const track = fixtureRoot(t, {});
  spawnSync("mkfifo", [join(track, "events.jsonl")]);
  assert.equal(resolveRaiseDecision(track, "01ABC", { runCli: () => null }), null);
});

test("one raise per node: two grown leaves each carry a record and ancestors take the sum", (t) => {
  const { baseDir, prDir, resolve } = growingCore(t);
  writeFileSync(join(baseDir, "js", "eager.js"), "a");
  writeFileSync(join(prDir, "js", "eager.js"), rnd(400));
  const both = (id) => (id === "D2" ? { node: "eager", bytes: 2, via: "file" } : resolve(id));
  const base = fixtureBudget();
  const pr = fixtureBudget({ raise: [{ decision: "D1", node: "core", bytes: 1 }, { decision: "D2", node: "eager", bytes: 2 }], raiseHistory: ["D1", "D2"] });
  const cap = (id, d) => { pr.nodes.find((n) => n.id === id).cap += d; };
  cap("core", 1); cap("eager", 2); cap("js-graph", 2); cap("p-total", 3); cap("p-cold", 3);
  const r = checkRaise(pr, base, both, evalBudget(pr, prDir), baseDir);
  assert.deepEqual(r.problems, []);
  assert.equal(r.bytesById.get("p-total"), 3);
  assert.equal(r.bytesById.get("p-cold"), 3);
});

// A PR raising rule `k` by `bytes`, judged with injected counts.
function ruleRaise({ k = "r10", bytes = 5, delta = bytes, pr = 271, base = 266, decision = { node: `rules.${k}`, bytes }, mutate = () => {}, ...over } = {}) {
  const baseBudget = fixtureBudget(), budget = fixtureBudget({ raise: [{ decision: "D1", node: `rules.${k}`, bytes }], raiseHistory: ["D1"] });
  if (budget.rules[k]) budget.rules[k].ceiling += delta;
  mutate(budget, baseBudget);
  const measures = "measures" in over ? over.measures : { pr: { [k]: pr }, base: () => base };
  const r = checkRaise(budget, baseBudget, () => decision, { rows: [] }, null, measures);
  return { ...r, budget, baseBudget, fails: r.problems.map((p) => p.fail).join("\n") };
}

test("a rule raise passes only when the measured rule count grows", () => {
  for (const [k, pr, base] of [["r10", 271, 266], ["r4", 3414, 3409]]) {
    const ok = ruleRaise({ k, pr, base });
    assert.deepEqual(ok.problems, [], k);
    assert.deepEqual(ok.authorized, [`rules.${k}`]);
    assert.deepEqual(checkStructure(ok.budget, ok.baseBudget, ok.authorized), []);
    for (const flat of [base, base - 1]) {
      const r = ruleRaise({ k, pr: flat, base });
      assert.match(r.fails, new RegExp(`rules.${k}: raise D1 finds no growth of rules.${k} in this PR; a raise travels with the code that needs it`));
      assert.deepEqual(r.authorized, []);
    }
  }
});

test("a rule raise fails closed on a missing count, a wrong decision or a wrong delta", () => {
  for (const pr of [undefined, null, NaN]) assert.match(ruleRaise({ measures: { pr: { r10: pr }, base: () => 266 } }).fails, /no measured PR count of rules\.r10/);
  assert.match(ruleRaise({ measures: null }).fails, /no measured PR count of rules\.r10/);
  for (const base of [undefined, null, NaN]) assert.match(ruleRaise({ measures: { pr: { r10: 271 }, base: () => base } }).fails, /no measured base count of rules\.r10/);
  assert.match(ruleRaise({ measures: { pr: { r10: 271 }, base: () => { throw new Error("no cargo"); } } }).fails, /no measured base count of rules\.r10 \(no cargo\)/);
  for (const decision of [null, { node: "core", bytes: 5 }, { node: "rules.r10", bytes: 4 }]) assert.match(ruleRaise({ decision }).fails, /does not resolve to a base owner decision/);
  assert.match(ruleRaise({ delta: 6 }).fails, /matches no cap increase of exactly bytes/);
  // An unknown rule fails whether the PR adds it or both budgets already carry it.
  assert.match(ruleRaise({ k: "r99" }).fails, /matches no cap increase/);
  const carried = (b, base) => { b.rules.r99 = { ceiling: 6 }; base.rules.r99 = { ceiling: 1 }; };
  assert.match(ruleRaise({ k: "r99", mutate: carried, measures: { pr: { r10: 271 }, base: () => 1 } }).fails, /no measured PR count of rules\.r99/);
});

test("a rule raise authorizes no byte node", () => {
  const r = ruleRaise({ mutate: (b) => { b.nodes.find((n) => n.id === "core").cap += 5; } });
  assert.match(r.fails, /core: cap raised 1000 -> 1005 B without an exact raise record/);
  assert.deepEqual(r.authorized, ["rules.r10"]);
  assert.equal(r.bytesById.size, 0);
  assert.match(checkStructure(r.budget, r.baseBudget, r.authorized).map((p) => p.fail).join(), /core: cap raised 1000 -> 1005 B without an authorized raise/);
});

test("the CLI measures the base named core only for a fresh rule raise", (t) => {
  const one = tinyWasm([["drop_in_place<A>", 2], ["b", 2]]), two = tinyWasm([["drop_in_place<A>", 2], ["drop_in_place<B>", 2]]);
  const raise = { node: "rules.r10", bytes: 1 };
  const ev = (type, payload) => JSON.stringify({ aggregate: "decision", aggregateId: "D1", by: "human:owner", type, payload }) + "\n";
  const tree = { "js/eager.js": "x", "js/core.wasm": one, "kernel/src/a.rs": "fn f() {}\n" };
  const dir = fixtureRoot(t, {
    ...Object.fromEntries(["base", "pr"].flatMap((r) => Object.entries(tree).map(([f, c]) => [`${r}/${f}`, c]))),
    "one.wasm": one, "two.wasm": two, "base/tools/size-gate.mjs": "", "base/tools/wasm-sections.mjs": "",
    "base/.track/events.jsonl": ev("decision.created", { accountable: "owner", sizeRaise: raise }) + ev("decision.option-selected", { optionId: "approve", sizeRaise: raise }) + ev("decision.outcome", { to: "go" }),
  });
  const budget = (ceiling, over) => {
    const b = fixtureBudget(over);
    b.familiesNode.cap = 7000;
    b.nodes.find((n) => n.id === "p-total").cap = 14500;
    b.rules.r10.ceiling = ceiling;
    return JSON.stringify(b);
  };
  writeFileSync(join(dir, "base", "size-budget.json"), budget(1));
  // An empty PATH hides cargo and the track CLI: any base build attempt fails.
  const run = (pr, named, ...extra) => {
    writeFileSync(join(dir, "pr", "size-budget.json"), pr);
    const r = spawnSync(process.execPath, [join(ROOT, "tools", "size-gate.mjs"), "--base-root", join(dir, "base"), "--pr-root", join(dir, "pr"), "--named", join(dir, named), ...extra], { encoding: "utf8", env: { PATH: "" } });
    return { status: r.status, out: r.stdout + r.stderr };
  };
  const raised = budget(2, { raise: [{ decision: "D1", ...raise }], raiseHistory: ["D1"] });
  const ordinary = run(budget(1), "one.wasm");
  assert.equal(ordinary.status, 0, ordinary.out);
  const grown = run(raised, "two.wasm", "--base-named", join(dir, "one.wasm"));
  assert.equal(grown.status, 0, grown.out);
  const flat = run(raised, "two.wasm", "--base-named", join(dir, "two.wasm"));
  assert.equal(flat.status, 1);
  assert.match(flat.out, /FAIL raise: rules\.r10: raise D1 finds no growth of rules\.r10 in this PR/);
  const unbuilt = run(raised, "two.wasm");
  assert.equal(unbuilt.status, 1);
  assert.match(unbuilt.out, /no measured base count of rules\.r10 \(named core build failed/);
});
