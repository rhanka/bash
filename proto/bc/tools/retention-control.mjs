// The retention control KR of 5.3 (lot BC-2r): from one named input `Kn` it builds the paired
// uncut files `K0u` (no retention) and `K0r` (the retention set `R` of 5.2 step 4, no cuts),
// strips and optimizes both with the shipped Binaryen arguments, and requires
// `abs(gzip(K0r) - gzip(K0u)) <= 0.01 * gzip(K0)` at Node gzip-9. It checks the retained
// identities on a names-kept twin (PT7, PT16) and runs the 40 eligible hand A cases on `K0`,
// `K0u` and `K0r`. Node built-ins only; the corpus imports load lazily so the pure readings
// stay testable without a build.
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";
import { components, sha256, toolBin } from "../../../tools/lib.mjs";
import { parseWasm } from "../../../tools/wasm-sections.mjs";
import { inputOf, loadSet } from "./case.mjs";
import { reduce, retention, RETENTION } from "./reduce.mjs";
import { sections, stripCustom, ulebAt } from "./wasm-write.mjs";

/** The KR allowance: 1 percent of `gzip(K0)` (5.3). */
export const KR_FRACTION = 0.01;
const ROOT = resolve(fileURLToPath(new URL(".", import.meta.url)), "../../..");
const HAND_A = join(ROOT, "proto/bc/corpus/hand/a.jsonl");
const PIN = join(ROOT, "proto/bc/corpus/eligible-a.json");

/** The 40 eligible hand A cases (3.7, BC-2r): stage A without the `unsupported` class. */
export const eligibleA = (cases) => cases.filter((c) => c.stage === "A" && c.class !== "unsupported");

/** The KR reading on gzip-9 sizes: the paired delta against 1 percent of `gzip(K0)`. */
export function krReading({ k0, k0u, k0r }) {
  const delta = k0r - k0u;
  const allowance = KR_FRACTION * k0;
  return { delta, allowance, holds: Math.abs(delta) <= allowance };
}
const measure = (bytes) => ({ raw: bytes.length, gzip9: gzipSync(bytes, { level: 9 }).length, sha256: sha256(bytes) });

/** The shipped `wasm-opt` arguments, then the `wasm-tools` validation of the build (PT4). */
function optimize(input, output, extra = []) {
  const def = components().kernel;
  const opt = spawnSync(toolBin("binaryen"), [...def.wasmOpt.args, ...extra, input, "-o", output], { encoding: "utf8", timeout: 600000 });
  if (opt.status !== 0) throw new Error(`wasm-opt: ${(opt.stderr ?? "").slice(0, 400)}`);
  const check = spawnSync(toolBin("wasm-tools"), ["validate", "--features", def.wasmOpt.features, output], { encoding: "utf8" });
  if (check.status !== 0) throw new Error(`wasm-tools validate: ${(check.stderr ?? "").slice(0, 400)}`);
  return readFileSync(output);
}

/** The retained function names of a module, through its exported table, element segment and names. */
function retainedNames(bytes) {
  const body = (id) => { const s = sections(bytes).find((x) => x.id === id); return s ? bytes.subarray(s.body, s.end) : null; };
  let p = ulebAt(body(7), 0).next;
  let table = -1;
  for (let i = 0, count = ulebAt(body(7), 0).value; i < count; i++) {
    const len = ulebAt(body(7), p); p = len.next;
    const name = Buffer.from(body(7).subarray(p, p + len.value)).toString("utf8"); p += len.value;
    const kind = body(7)[p++];
    const idx = ulebAt(body(7), p); p = idx.next;
    if (name === RETENTION && kind === 1) table = idx.value;
  }
  if (table < 0) throw new Error(`no exported retention table ${RETENTION}`);
  const names = new Map(parseWasm(bytes).functions.map((f) => [f.index, f.name]));
  const out = [];
  let q = ulebAt(body(9), 0).next;
  for (let i = 0, count = ulebAt(body(9), 0).value; i < count; i++) {
    const flags = ulebAt(body(9), q); q = flags.next;
    let target = 0;
    if (flags.value === 2) { const t = ulebAt(body(9), q); q = t.next; target = t.value; }
    else if (flags.value !== 0) { if (flags.value === 1 || flags.value === 3) q++; continue; }
    while (body(9)[q++] !== 0x0b) { /* the offset expression of this construct is `i32.const 0` */ }
    if (flags.value === 2) q++; // the element kind byte
    const len = ulebAt(body(9), q); q = len.next;
    for (let k = 0; k < len.value; k++) { const v = ulebAt(body(9), q); q = v.next; if (target === table) out.push(names.get(v.value)); }
  }
  return out;
}

/** Runs the eligible cases on the default kernel and on two modules, against the recorded results. */
async function checkCorpus(cases, modules) {
  const [{ runCase }, dist] = await Promise.all([import("./run.mjs"), import("../../../dist/js/kernel/kernel.js")]);
  const failures = [];
  for (const [name, bytes] of modules) {
    const kernel = bytes === null ? undefined : {
      module: new WebAssembly.Module(bytes),
      instantiate: (get, imps, _core, options) => dist.instantiate(get, imps, (mod, im2) => new WebAssembly.Instance(mod, im2), options),
    };
    for (const c of cases) {
      const got = await runCase(inputOf(c), kernel ? { kernel } : {});
      if (JSON.stringify(got) !== JSON.stringify(c.expect)) failures.push({ module: name, id: c.id, got });
    }
  }
  return failures;
}

/**The paired control: builds `K0u` and `K0r` from `named`, measures KR and checks both files. */
export async function retentionControl({ named = "tmp/size-named/kernel.core.wasm", def = "dist/js/kernel/kernel.core.wasm", out = "tmp/bc2r", buildNamed = false } = {}) {
  const namedPath = buildNamed
    ? (await import("../../../tools/size-gate.mjs")).buildNamedCore(ROOT, JSON.parse(readFileSync(join(ROOT, "size-budget.json"), "utf8")))
    : resolve(ROOT, named);
  mkdirSync(join(ROOT, out), { recursive: true });
  const at = (f) => join(ROOT, out, f);
  const buf = readFileSync(namedPath);
  const info = parseWasm(buf);
  const keep = retention(info.functions);
  writeFileSync(at("k0u-pre.wasm"), stripCustom(buf));
  const k0u = optimize(at("k0u-pre.wasm"), at("k0u.wasm"));
  // No cuts: an area that matches nothing reuses `reduce` for the retention construct alone.
  const rooted = reduce(buf, { area: "__none__", ran: {}, pins: [], retain: keep });
  if (rooted.cuts.length) throw new Error(`the uncut control cut ${rooted.cuts.length} leaders`);
  writeFileSync(at("k0r-prestrip.wasm"), rooted.bytes);
  writeFileSync(at("k0r-pre.wasm"), stripCustom(rooted.bytes));
  const k0r = optimize(at("k0r-pre.wasm"), at("k0r.wasm"));
  const twin = optimize(at("k0r-prestrip.wasm"), at("k0r-named.wasm"), ["-g"]);
  const expected = info.functions.filter((f) => keep.includes(f.index)).map((f) => f.name).sort().join("\n");
  const identities = retainedNames(twin).sort().join("\n") === expected;
  const mK0 = measure(readFileSync(resolve(ROOT, def)));
  const mK0u = measure(k0u);
  const mK0r = measure(k0r);
  const kr = krReading({ k0: mK0.gzip9, k0u: mK0u.gzip9, k0r: mK0r.gzip9 });
  const cases = eligibleA(loadSet(HAND_A));
  const pin = JSON.parse(readFileSync(PIN, "utf8"));
  const pinHolds = pin.count === cases.length && JSON.stringify(pin.ids) === JSON.stringify(cases.map((c) => c.id));
  const corpus = await checkCorpus(cases, [["K0", null], ["K0u", k0u], ["K0r", k0r]]);
  const evidence = {
    lot: "BC-2r", control: "KR", named: { path: namedPath, ...measure(buf) }, retentionEntries: keep.length,
    K0: mK0, K0u: mK0u, K0r: mK0r, kr,
    retentionIdentities: { twin: "k0r-named.wasm", holds: identities },
    eligibleA: { pin: "proto/bc/corpus/eligible-a.json", pinHolds, count: cases.length, ok: cases.filter((c) => c.class === "ok").length, err: cases.filter((c) => c.class === "err").length },
    corpus: { runs: cases.length * 3, failures: corpus },
    holds: kr.holds && identities && pinHolds && corpus.length === 0,
  };
  writeFileSync(at("evidence.json"), `${JSON.stringify(evidence, null, 2)}\n`);
  return evidence;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const arg = (flag, dflt) => { const i = process.argv.indexOf(flag); return i < 0 ? dflt : process.argv[i + 1]; };
  const evidence = await retentionControl({ named: arg("--named", "tmp/size-named/kernel.core.wasm"), def: arg("--default", "dist/js/kernel/kernel.core.wasm"), out: arg("--out", "tmp/bc2r"), buildNamed: process.argv.includes("--build-named") });
  console.log(JSON.stringify(evidence, null, 2));
  process.exitCode = evidence.holds ? 0 : 1;
}
