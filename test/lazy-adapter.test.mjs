// The default entry defers the Node FS adapters behind a first-use Proxy (Gate L2 M1). The
// deferred export must behave like the real class from `dist/js/node/adapters.js`: each probe runs
// in a fresh process once on the real class and once on the deferred export, and the results match.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const adaptersUrl = pathToFileURL(join(root, "dist/js/node/adapters.js")).href;
const indexUrl = pathToFileURL(join(root, "dist/js/index.js")).href;
const built = existsSync(join(root, "dist/js/node/adapters.js"));

const PROBE = `
const [url, name, dir] = process.argv.slice(1);
const C = (await import(url))[name];
const opts = name === "OverlayFs" ? { root: dir, mountPoint: "/" } : { root: dir };
const r = {};
const t = (k, f) => { try { r[k] = f(); } catch (e) { r[k] = "throws " + e.constructor.name + ": " + e.message; } };
t("typeof", () => typeof C);
t("keys", () => Object.keys(C));
t("spread", () => Object.keys({ ...C }));
t("ownKeys", () => Reflect.ownKeys(C).map(String));
t("protoDesc", () => { const d = Object.getOwnPropertyDescriptor(C, "prototype"); return { ...d, value: d.value === C.prototype }; });
t("descs", () => Object.entries(Object.getOwnPropertyDescriptors(C)).map(([k, d]) => [k, d.writable, d.enumerable, d.configurable, typeof d.value]));
t("nameLength", () => [C.name, C.length]);
t("call", () => C(opts));
t("callThis", () => C.call({}, opts));
t("getProto", () => Object.getPrototypeOf(C) === Function.prototype);
t("tag", () => Object.prototype.toString.call(C));
t("hasInstance", () => [({}) instanceof C, C[Symbol.hasInstance] === Function.prototype[Symbol.hasInstance]]);
t("assign", () => { C.x = 1; return [C.x, "x" in C, Object.keys(C), Object.getOwnPropertyDescriptor(C, "x")]; });
t("delete", () => [delete C.x, "x" in C, Reflect.deleteProperty(C, "prototype"), Reflect.ownKeys(C).map(String)]);
t("define", () => [Reflect.defineProperty(C, "k", { value: 3 }), Object.getOwnPropertyDescriptor(C, "k")]);
t("ctor", () => { const i = new C(opts); return [i.constructor === C, i instanceof C, Object.getPrototypeOf(i) === C.prototype, typeof i.readFile]; });
t("ctorDesc", () => { const d = Object.getOwnPropertyDescriptor(C.prototype, "constructor"); return [d.value === C, d.writable, d.enumerable, d.configurable]; });
t("protoKeys", () => Reflect.ownKeys(C.prototype).map(String));
t("subclass", () => {
  class X extends C { constructor(o) { super(o); this.y = 2; } static s() { return super.name; } }
  const i = new X(opts);
  return [i instanceof X, i instanceof C, i.y, i.constructor === X, Object.getPrototypeOf(X) === C, typeof i.readFile, X.s(), X.k];
});
t("setProto", () => {
  const P = Object.create(Function.prototype, { marker: { value: 7 } });
  const ok = Reflect.setPrototypeOf(C, P);
  const out = [ok, C.marker, Object.getPrototypeOf(C) === P];
  Object.setPrototypeOf(C, Function.prototype);
  return out;
});
t("freeze", () => {
  Object.freeze(C);
  return [Object.isFrozen(C), Object.isSealed(C), Object.isExtensible(C), Reflect.set(C, "z", 1), Reflect.defineProperty(C, "w", { value: 1 }),
    Reflect.setPrototypeOf(C, Object.prototype), Reflect.ownKeys(C).map(String), Object.keys({ ...C })];
});
t("afterFreeze", () => { const i = new C(opts); return [i instanceof C, i.constructor === C]; });
process.stdout.write(JSON.stringify(r));
`;

function probe(url, name) {
  const run = spawnSync(process.execPath, ["--input-type=module", "-e", PROBE, url, name, join(root, "test")], { encoding: "utf8" });
  assert.equal(run.status, 0, run.stderr);
  return JSON.parse(run.stdout);
}

for (const name of ["OverlayFs", "ReadWriteFs"]) {
  test(`deferred ${name} matches the real class under reflection, freeze, new and subclassing`, { skip: !built && "dist not built" }, () => {
    const real = probe(adaptersUrl, name);
    const deferred = probe(indexUrl, name);
    assert.match(real.call, /^throws TypeError: Class constructor/);
    assert.deepEqual(real.ctor, [true, true, true, "function"]);
    assert.deepEqual(deferred, real);
  });
}

test("deferred adapters load only on first use and keep the documented toString residue", { skip: !built && "dist not built" }, () => {
  const js = `
    const m = await import(process.argv[1]);
    const before = typeof m.OverlayFs;
    console.error("PROBE-MARK");
    const s = String(m.OverlayFs);
    process.stdout.write(JSON.stringify([before, s, Object.keys(m.OverlayFs)]));`;
  const run = spawnSync(process.execPath, ["--input-type=module", "-e", js, indexUrl], {
    encoding: "utf8", env: { ...process.env, NODE_DEBUG: "esm" },
  });
  assert.equal(run.status, 0, run.stderr);
  const [before, s, keys] = JSON.parse(run.stdout);
  assert.equal(before, "function");
  // Function.prototype.toString cannot see through a Proxy: it reports native code, not the class source.
  assert.equal(s, "function () { [native code] }");
  assert.deepEqual(keys, []);
  const mark = run.stderr.indexOf("PROBE-MARK");
  assert.notEqual(mark, -1);
  assert.ok(run.stderr.indexOf("dist/js/node/adapters.js") > mark, "adapters load on first use, not on import");
});
