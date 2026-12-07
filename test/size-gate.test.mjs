// Size gate tests (lot SZ-0a). Hermetic: fixtures are generated at runtime under
// the worktree tmp/ (git-ignored); no dist/ build is needed. Run with:
// node --test test/size-gate.test.mjs
import { strict as assert } from "node:assert";
import { spawnSync } from "node:child_process";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { checkRaise, countPanicSites, evalBudget, loadBudget, projection, ruleCounts } from "../tools/size-gate.mjs";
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
  families: [{ id: "fs", cap: 7000, files: [], unbuilt: true }],
  rules: { r1: { ceiling: 49 }, r3: { ceiling: 61 }, r5: { ceiling: 6 }, r6: { ceiling: 21 }, r10: { ceiling: 266 }, r4: { ceiling: 3409 } },
  raise: over.raise ?? [],
  raiseHistory: over.raiseHistory ?? [],
  ...over.budget,
});

function fixtureRoot(t, files) {
  const dir = join(TMP, t.name.replaceAll(/\W+/g, "-"));
  rmSync(dir, { recursive: true, force: true });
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

test("raise without an exact record fails; an exact recorded decision passes", () => {
  const base = fixtureBudget();
  const raised = fixtureBudget();
  raised.nodes.find((n) => n.id === "core").cap = 1001;
  assert.match(checkRaise(raised, base, () => true).map((p) => p.fail).join(), /without an exact raise record/);
  const ok = fixtureBudget({ raise: [{ decision: "OD1x", node: "core", oldCap: 1000, newCap: 1001 }], raiseHistory: ["OD1x"] });
  ok.nodes.find((n) => n.id === "core").cap = 1001;
  assert.deepEqual(checkRaise(ok, base, () => true), []);
  const reused = fixtureBudget({ raise: [{ decision: "OD1x", node: "core", oldCap: 1000, newCap: 1001 }], raiseHistory: ["OD1x"] });
  reused.nodes.find((n) => n.id === "core").cap = 1001;
  assert.match(checkRaise(reused, { ...base, raiseHistory: ["OD1x"] }, () => true).map((p) => p.fail).join(), /already in the raise history/);
  assert.equal(checkRaise(ok, null, () => false)[0].notice.includes("initial caps"), true);
});

test("projection is unproven before G2 and fails above target", (t) => {
  const dir = fixtureRoot(t, { "js/eager.js": Buffer.from("x"), "js/core.wasm": tinyWasm([["a", 2]]) });
  const m = evalBudget(fixtureBudget(), dir);
  const p = projection(fixtureBudget(), m);
  assert.equal(p.status, "unproven");
  const tiny = fixtureBudget({ budget: { targets: { pTotal: 1, pCold: 1 } } });
