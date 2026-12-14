// `C[A]` of spec 5.2, for the exit gate of lot BC-2b (7.2): it instruments the named core `Kn`, runs
// corpus A on the twin under the four slicings of step 2, unions the maps, reduces `A_old` with that map
// and the committed pin list, adds the retention set of step 4, strips and optimizes the result with the
// shipped `wasm-opt` arguments, then replays corpus A under the same slicings. `C[A]` is valid when it
// validates, gives the results of the twin under every slicing, and gives the recorded expectation under
// the unbounded one. The stub of step 7 must validate and instantiate. Node built-ins only.
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";
import { instantiate } from "../../../dist/js/kernel/kernel.js";
import { components, toolBin } from "../../../tools/lib.mjs";
import { parseWasm } from "../../../tools/wasm-sections.mjs";
import { inputOf, loadDir } from "./case.mjs";
import { coverageImage, readMap, unionMap } from "./coverage.mjs";
import { instrument } from "./instrument.mjs";
import { closure, reduce, retention, stub } from "./reduce.mjs";
import { runCase } from "./run.mjs";
import { stripCustom } from "./wasm-write.mjs";

const HAND = fileURLToPath(new URL("../corpus/hand/", import.meta.url));
/** The slicings of 5.2 step 2: the work limit of the run, `null` for the unbounded one. */
export const SLICES = [1, 7, 4096, null];

/** The facade hook that keeps the instance and its imports, so the map is read between two export calls. */
const hook = (module, capture) => ({
  module,
  instantiate: (getCoreModule, imports, _core, options) =>
    instantiate(getCoreModule, imports, (mod, imps) => {
      capture.imports = imps;
      return (capture.current = new WebAssembly.Instance(mod, imps));
    }, options),
});

/** One case on one module under one slicing, and the leaders it marked when the module has a map. */
async function slice(module, traced, c, work, mapped = true) {
  const capture = { current: null, imports: null };
  const limits = work === null ? c.limits : { ...(c.limits ?? {}), maxWorkUnits: work };
  const result = await runCase({ ...inputOf(c), limits }, { kernel: hook(module, capture) });
  if (!mapped || !capture.current) return { result, map: {}, imports: capture.imports };
  const image = coverageImage({ exports: capture.current.exports }, traced.meta);
  return { result, map: readMap(image, traced.table), imports: capture.imports };
}

/** The `wasm-tools validate` of a module with the feature list of the shipped build (point PT4). */
export function validate(path) {
  const def = components().kernel;
  const check = spawnSync(toolBin("wasm-tools"), ["validate", "--features", def.wasmOpt.features, path], { encoding: "utf8" });
  if (check.status !== 0) throw new Error(`wasm-tools validate: ${(check.stderr ?? "").slice(0, 400)}`);
  return path;
}

/** The shipped `wasm-opt` arguments on a core, then the `wasm-tools` validation of the build. */
export function optimize(input, output) {
  const def = components().kernel;
  const opt = spawnSync(toolBin("binaryen"), [...def.wasmOpt.args, input, "-o", output], { encoding: "utf8", timeout: 600000 });
  if (opt.status !== 0) throw new Error(`wasm-opt: ${(opt.stderr ?? "").slice(0, 400)}`);
  return validate(output);
}

/** The pipeline of 5.2 steps 2 to 6 for one stage: `core` is `Kn`, `pins` the committed list. */
export async function reduceStage({ core, stage = "A", area = "A_old", pins = [], out = "tmp/bc2b" }) {
  mkdirSync(out, { recursive: true });
  const named = readFileSync(core);
  const traced = instrument(named);
  const tracedPath = join(out, "instrumented.wasm");
  writeFileSync(tracedPath, traced.bytes);
  const tracedModule = new WebAssembly.Module(traced.bytes);
  const cases = loadDir(HAND).filter((c) => c.stage === stage);
  let map = {};
  const before = [];
  let imports = null;
  for (const c of cases) for (const work of SLICES) {
    const run = await slice(tracedModule, traced, c, work);
    map = unionMap(map, run.map);
    imports ??= run.imports;
    before.push({ id: c.id, work, result: run.result });
  }
  const info = parseWasm(named);
  const keep = retention(info.functions);
  const reduced = reduce(named, { area, ran: map, pins, retain: keep });
  const stripped = stripCustom(reduced.bytes);
  writeFileSync(join(out, "c-a-pre.wasm"), stripped);
  const cA = optimize(join(out, "c-a-pre.wasm"), join(out, "c-a.wasm"));
  const bytes = readFileSync(cA);
  const after = [];
  const module = new WebAssembly.Module(bytes);
  for (const c of cases) for (const work of SLICES) {
    const run = await slice(module, traced, c, work, false);
    after.push({ id: c.id, work, result: run.result });
  }
  const failures = [];
  for (const [i, want] of before.entries()) {
    const got = after[i];
    if (JSON.stringify(got.result) !== JSON.stringify(want.result)) failures.push({ id: got.id, work: got.work, why: `slicing differs: ${JSON.stringify(got.result)}` });
    const recorded = cases.find((c) => c.id === got.id)?.expect;
    if (want.work === null && JSON.stringify(want.result) !== JSON.stringify(recorded)) failures.push({ id: want.id, why: `the instrumented twin differs from the corpus: ${JSON.stringify(want.result)}` });
  }
  // The stub of step 7 is a diagnostic: it must validate and link against the imports of a real instance.
  const stubbed = stub(named, { area, retain: keep });
  const stubPath = join(out, "stub.wasm");
  writeFileSync(stubPath, stubbed.bytes);
  let stubValid = true;
  let stubLinked = true;
  try { validate(stubPath); } catch (e) { stubValid = false; failures.push({ id: "stub", why: e.message }); }
  try { new WebAssembly.Instance(new WebAssembly.Module(stubbed.bytes), imports ?? {}); } catch (e) {
    stubLinked = false;
    failures.push({ id: "stub", why: `does not instantiate: ${e.message}` });
  }
  return {
    out,
    core: { path: core, raw: named.length, gzip9: info.gzip9, functions: info.functions.length },
    traced: { path: tracedPath, raw: traced.bytes.length, leaders: traced.table.length },
    map: { functions: Object.keys(map).length, leaders: Object.values(map).reduce((n, o) => n + o.length, 0) },
    area, pins: pins.length, retention: keep.length, cuts: reduced.cuts.length,
    cA: { path: cA, raw: bytes.length, gzip9: gzipSync(bytes, { level: 9 }).length, pre: stripped.length, preGzip9: gzipSync(stripped, { level: 9 }).length },
    stub: { path: stubPath, raw: stubbed.bytes.length, cuts: stubbed.cuts.length, valid: stubValid, linked: stubLinked },
    closure: closure({ pins, repetitions: 1 }),
    cases: cases.length, slices: SLICES, runs: before.length,
    failures,
  };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const arg = (flag, dflt) => {
    const i = process.argv.indexOf(flag);
    return i < 0 ? dflt : process.argv[i + 1];
  };
  const core = arg("--core", "tmp/size-named/kernel.core.wasm");
  const pinsFile = arg("--pins", null);
  const pins = pinsFile ? JSON.parse(readFileSync(pinsFile, "utf8")).pins ?? [] : [];
  const evidence = await reduceStage({ core, stage: arg("--stage", "A"), area: arg("--area", "A_old"), pins, out: arg("--out", "tmp/bc2b") });
  writeFileSync(join(evidence.out, "evidence.json"), `${JSON.stringify(evidence, null, 2)}\n`);
  console.log(JSON.stringify({ ...evidence, failures: evidence.failures.length ? evidence.failures : 0 }, null, 2));
  process.exitCode = evidence.failures.length === 0 ? 0 : 1;
}
