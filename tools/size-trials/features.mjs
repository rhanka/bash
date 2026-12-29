// Lot C1. Planning, probing and evaluation do not launch build tools.
import assert from "node:assert/strict";
import { lstatSync, readFileSync, realpathSync } from "node:fs";
import { isAbsolute, join, relative, resolve, sep } from "node:path";
import { pathToFileURL } from "node:url";
import { components, repoRoot, sha256 } from "../lib.mjs";
import { ABORT_PASSES, stripPanicData } from "../strip-panic-relocs.mjs";
import { readCoreSections } from "../wasm-sections.mjs";
import { measureArtifact } from "./std.mjs";

export { measureArtifact };

const TARGET_FEATURES = {
  none: [],
  "tail-call": ["tail-call"],
  "extended-const": ["extended-const"],
  both: ["tail-call", "extended-const"],
};
export const ARMS = Object.freeze(Object.keys(TARGET_FEATURES));
export const ENGINE_FLOORS = Object.freeze({
  "tail-call": Object.freeze({ chrome: "112", firefox: "121", safari: "18.2", node: "20.0" }),
  "extended-const": Object.freeze({ chrome: "114", firefox: "112", safari: "17.4", node: "21.0" }),
  both: Object.freeze({ chrome: "114", firefox: "121", safari: "18.2", node: "22.12" }),
});

const KERNELS = ["kernel", "kernel-test"];
const TARGET = "wasm32-wasip2";

function isolatedOutDir(root, outDir) {
  if (typeof outDir !== "string" || !outDir || outDir.split(sep).includes("..")) {
    throw new Error("outDir must be a path without parent components");
  }
  const path = resolve(root, outDir);
  const local = relative(join(root, "tmp"), path);
  if (!local || local === ".." || local.startsWith(`..${sep}`) || isAbsolute(local)) {
    throw new Error(`outDir must be strictly inside repository tmp/: ${path}`);
  }
  if (["refs", "bench-engines"].includes(local.split(sep)[0])) {
    throw new Error(`outDir must be outside shared scratch directories: ${path}`);
  }
  let current = root;
  for (const part of relative(root, path).split(sep)) {
    current = join(current, part);
    const entry = lstatSync(current, { throwIfNoEntry: false });
    if (!entry) break;
    if (!entry.isDirectory()) throw new Error(`outDir component must be a real directory: ${current}`);
  }
  return path;
}

export function buildArmSpec(arm, {
  root = repoRoot, outDir = `tmp/size-c1-${arm}`, toolchain = "1.96.0", env = process.env,
} = {}) {
  if (!ARMS.includes(arm)) throw new Error(`unknown feature arm: ${arm}`);
  if (typeof toolchain !== "string" || toolchain.trim() !== toolchain ||
      !/^(?:\d+\.\d+\.\d+|nightly-\d{4}-\d{2}-\d{2})$/.test(toolchain)) {
    throw new Error(`toolchain must be a pinned release or dated nightly: ${toolchain}`);
  }
  if (typeof root !== "string" || !root) throw new TypeError("root must be a directory path");
  root = resolve(root);
  if (realpathSync(root) !== root || !lstatSync(root).isDirectory() || /\s/.test(root)) {
    throw new Error(`root must be a real directory without whitespace: ${root}`);
  }

  const features = [...TARGET_FEATURES[arm]];
  const stage = isolatedOutDir(root, outDir);
  const definitions = components(root);
  const builds = {};
  for (const name of KERNELS) {
    const def = definitions[name];
    const base = def.wasmOpt;
    // Keep the release flags in tools/build.mjs as the baseline.
    const rustflags = [
      "-C link-self-contained=no", "-C link-arg=--no-entry", "-C link-arg=--skip-wit-component",
      `--remap-path-prefix=${root}=.`, "-C link-arg=--emit-relocs",
    ];
    if (features.length) rustflags.push(`-C target-feature=${features.map(feature => `+${feature}`).join(",")}`);
    const mvp = base.args.indexOf("--mvp-features");
    if (mvp !== 0 || base.args.lastIndexOf("--mvp-features") !== mvp) {
      throw new Error(`${name}: expected a single --mvp-features before optimization flags`);
    }
    const wasmOpt = {
      args: [base.args[0], ...features.map(feature => `--enable-${feature}`), ...base.args.slice(1)],
      features: [base.features, ...features].join(","),
    };
    const targetDir = isolatedOutDir(root, join(stage, name, "target"));
    const releaseDir = isolatedOutDir(root, join(targetDir, TARGET, "release"));
    const artifactPath = join(releaseDir, `${def.crate.replaceAll("-", "_")}.wasm`);
    const artifact = lstatSync(artifactPath, { throwIfNoEntry: false });
    if (artifact && !artifact.isFile()) throw new Error(`artifact must be a regular file: ${artifactPath}`);
    const crateFeatures = def.features?.length ? ["--features", def.features.join(",")] : [];
    builds[name] = {
      ...def, wasmOpt, arm, component: name, cwd: root, outDir: join(stage, name),
      command: "cargo",
      args: [`+${toolchain}`, "build", "--release", "--locked", "--offline", "--target", TARGET, "-p", def.crate, ...crateFeatures],
      artifactPath,
      env: {
        ...env, LC_ALL: "C", TZ: "UTC", CARGO_TARGET_DIR: targetDir,
        RUSTFLAGS: rustflags.join(" "), CARGO_ENCODED_RUSTFLAGS: undefined,
      },
    };
  }
  return { arm, features, toolchain, outDir: stage, components: { probe: definitions.probe, ...builds } };
}

const PROBE_HEADER = "0061736d01000000";
const PROBE_TYPE_AND_FUNCTION = "01040160000003020100";
const PROBE_EXTENDED_GLOBAL = "0609017f00410141026a0b";
const PROBE_TAIL_CODE = "0a0601040012000b";
const PROBE_INVALID_CODE = "0a05010300ff0b";

export function probeFeatures(validate = bytes => WebAssembly.validate(bytes)) {
  const probe = (...sections) => validate(Buffer.from(PROBE_HEADER + sections.join(""), "hex"));
  return {
    "tail-call": probe(PROBE_TYPE_AND_FUNCTION, PROBE_TAIL_CODE),
    "extended-const": probe(PROBE_EXTENDED_GLOBAL),
    both: probe(PROBE_TYPE_AND_FUNCTION, PROBE_EXTENDED_GLOBAL, PROBE_TAIL_CODE),
    invalid: probe(PROBE_TYPE_AND_FUNCTION, PROBE_INVALID_CODE),
  };
}

class Reader {
  constructor(bytes, start, end) {
    this.bytes = bytes;
    this.pos = start;
    this.end = end;
  }

  skip(count) {
    if (count > this.end - this.pos) throw new Error(`truncated Wasm field at offset ${this.pos}`);
    this.pos += count;
  }

  byte() {
    const pos = this.pos;
    this.skip(1);
    return this.bytes[pos];
  }

  u32() {
    let value = 0;
    for (let i = 0; i < 5; i++) {
      const byte = this.byte();
      if (i === 4 && byte > 0x0f) break;
      value += (byte & 0x7f) * 2 ** (7 * i);
      if (byte < 0x80) return value;
    }
    throw new Error("invalid Wasm u32");
  }

  // The engine has already validated the sign padding and value range.
  signed(width) {
    for (let i = 0; i < width; i++) {
      if (this.byte() < 0x80) return;
    }
    throw new Error("overlong Wasm signed immediate");
  }

  vector(readItem) {
    for (let count = this.u32(); count > 0; count--) readItem();
  }

  done() {
    if (this.pos !== this.end) throw new Error(`unexpected Wasm bytes at offset ${this.pos}`);
  }
}

function valueType(reader) {
  if ([0x63, 0x64].includes(reader.byte())) reader.signed(5); // Typed reference with a heap type.
}

function constantImmediate(op, reader) {
  switch (op) {
    case 0x41: reader.signed(5); return true;
    case 0x42: reader.signed(10); return true;
    case 0x43: reader.skip(4); return true;
    case 0x44: reader.skip(8); return true;
    case 0xd0: reader.signed(5); return true; // ref.null
    default: return false;
  }
}

function initExpr(reader) {
  let extended = false;
  for (let op = reader.byte(); op !== 0x0b; op = reader.byte()) {
    if ((op >= 0x6a && op <= 0x6c) || (op >= 0x7c && op <= 0x7e)) extended = true;
    else if (op === 0x23 || op === 0xd2) reader.u32(); // global.get / ref.func
    else if (!constantImmediate(op, reader)) throw new Error(`unsupported Wasm initializer opcode 0x${op.toString(16)}`);
  }
  return Number(extended);
}

function codeBody(reader, counts) {
  reader.vector(() => { reader.u32(); valueType(reader); }); // Local declarations.
  while (reader.pos < reader.end) {
    const op = reader.byte();
    if (op === 0x12) counts.returnCall++;
    if (op === 0x13) counts.returnCallIndirect++;

    if (op >= 0x02 && op <= 0x04) reader.signed(5); // Block type.
    else if (op === 0x0e) { reader.vector(() => reader.u32()); reader.u32(); } // br_table and default.
    else if (op === 0x11 || op === 0x13) { reader.u32(); reader.u32(); }
    else if (op >= 0x28 && op <= 0x3e) {
      if (reader.u32() > 4) throw new Error("unsupported Wasm memory argument");
      reader.u32();
    }
    else if ([0x0c, 0x0d, 0x10, 0x12, 0x3f, 0x40, 0xd2].includes(op) || (op >= 0x20 && op <= 0x26)) reader.u32();
    else if (op === 0x1c) reader.vector(() => valueType(reader));
    else if (op === 0xfc) {
      const sub = reader.u32();
      if ([8, 10, 12, 14].includes(sub)) { reader.u32(); reader.u32(); }
      else if ([9, 11, 13, 15, 16, 17].includes(sub)) reader.u32();
      else if (sub > 7) throw new Error(`unsupported Wasm opcode 0xfc ${sub}`);
    } else if (!(op <= 0x01 || [0x05, 0x0b, 0x0f, 0x1a, 0x1b, 0xd1].includes(op) ||
        (op >= 0x45 && op <= 0xc4) || constantImmediate(op, reader))) {
      throw new Error(`unsupported Wasm opcode 0x${op.toString(16)}`);
    }
  }
}

export function auditOpcodes(bytes) {
  const { sections } = readCoreSections(bytes);
  if (!WebAssembly.validate(bytes)) throw new Error("invalid Wasm core module");
  const counts = { returnCall: 0, returnCallIndirect: 0, extendedConst: { global: 0, data: 0, elem: 0 } };
  for (const { id, payloadOffset, end } of sections) {
    if (![6, 9, 10, 11].includes(id)) continue;
    const reader = new Reader(bytes, payloadOffset, end);
    reader.vector(() => {
      if (id === 6) {
        valueType(reader);
        reader.byte(); // Mutability.
        counts.extendedConst.global += initExpr(reader);
      } else if (id === 9) {
        const flags = reader.u32();
        if (flags === 2 || flags === 6) reader.u32(); // Explicit table index.
        if ((flags & 1) === 0) counts.extendedConst.elem += initExpr(reader);
        if (flags >= 4) {
          if (flags !== 4) valueType(reader);
          reader.vector(() => { counts.extendedConst.elem += initExpr(reader); });
        } else {
          if (flags !== 0) reader.byte(); // Element kind.
          reader.vector(() => reader.u32());
        }
      } else if (id === 10) {
        const length = reader.u32();
        const start = reader.pos;
        reader.skip(length);
        codeBody(new Reader(bytes, start, reader.pos), counts);
      } else {
        const flags = reader.u32();
        if (flags === 2) reader.u32(); // Explicit memory index.
        if (flags !== 1) counts.extendedConst.data += initExpr(reader);
        reader.skip(reader.u32());
      }
    });
    reader.done();
  }
  return counts;
}

const byteCount = value => Number.isSafeInteger(value) && value >= 0;
const validHash = value => typeof value === "string" && value.length === 64 && /^[a-f0-9]{64}$/.test(value);
const PERF_LIMIT = 0.02;

function evidenceIssues(label, result) {
  if (!result || typeof result !== "object") return [`${label}: missing result`];
  if (result.error) return [`${label}: ${result.error}`];
  const reasons = [];
  if (![result.raw, result.gzip, result.br].every(byteCount)) {
    reasons.push(`${label}: missing or invalid raw, gzip-9 or Brotli-11 byte counts`);
  }
  if (!validHash(result.sha256) || (result.kernelTestSha256 !== undefined && !validHash(result.kernelTestSha256))) {
    reasons.push(`${label}: missing or invalid SHA-256`);
  }
  if (result.relocationProof?.status !== "ok") {
    reasons.push(`${label}: relocation proof failed (${result.relocationProof?.reason ?? "proof status is missing or failed"})`);
  }
  return reasons;
}

function opcodeIssues(label, arm, opcodes) {
  const tail = [opcodes?.returnCall, opcodes?.returnCallIndirect];
  const extended = ["global", "data", "elem"].map(section => opcodes?.extendedConst?.[section]);
  const reasons = [];
  for (const [feature, counts] of [["tail-call", tail], ["extended-const", extended]]) {
    if (!counts.every(byteCount)) {
      reasons.push(`${label}: missing or invalid ${feature} opcode counts`);
      continue;
    }
    const emitted = counts.some(count => count > 0);
    const required = TARGET_FEATURES[arm].includes(feature);
    if (required && !emitted) reasons.push(`${label}: no emitted ${feature} opcodes`);
    if (!required && emitted) reasons.push(`${label}: unexpected ${feature} opcodes`);
  }
  return reasons;
}

function checkIssues(label, result, { requireStackStress, requireToolValidation }) {
  const reasons = [];
  for (const [key, required, name] of [
    ["stackStress", requireStackStress, "stack stress"],
    ["toolValidation", requireToolValidation, "tool validation"],
  ]) {
    const value = result?.[key];
    if (value === false) reasons.push(`${label}: ${name} failed`);
    else if (value !== true && (required || value !== undefined)) reasons.push(`${label}: missing or invalid ${name} flag`);
  }
  return reasons;
}

function perfIssues(label, perf, required) {
  const reasons = [];
  for (const metric of ["M1", "M4"]) {
    const regression = perf?.[metric];
    if (!Number.isFinite(regression) || regression < -1) {
      if (required || regression !== undefined) reasons.push(`${label}: missing or invalid paired ${metric} regression`);
    } else if (regression > PERF_LIMIT) {
      reasons.push(`${label}: paired ${metric} regression ${regression} exceeds ${PERF_LIMIT}`);
    }
  }
  return reasons;
}

// Evidence is keyed by arm. perf.M1 and perf.M4 are paired relative changes
// against none (0.02 means 2%). With repeats, supply artifact evidence for every
// arm. A single paired benchmark is sufficient, but reported repeats are checked.
export function evaluateFeatureTrial(results, {
  minSavingBytes = 3000, requirePerf = true, requireStackStress = true,
  requireToolValidation = true, acceptRaisedFloor = false,
} = {}) {
  if (!byteCount(minSavingBytes)) throw new Error("minSavingBytes must be a nonnegative integer");
  const requireChecks = { requireStackStress: requireStackStress !== false, requireToolValidation: requireToolValidation !== false };
  const audit = {};
  const repeat = ARMS.some(arm => results?.[arm]?.repeat !== undefined);
  const unknown = Object.keys(results ?? {}).filter(arm => !ARMS.includes(arm));
  const trialIssues = unknown.map(arm => `unknown arm result: ${arm}`);
  for (const arm of ARMS) {
    const result = results?.[arm];
    const reasons = evidenceIssues(arm, result);
    if (repeat) {
      reasons.push(...evidenceIssues(`${arm} repeat`, result?.repeat));
      if (result && result.repeat &&
          (result.sha256 !== result.repeat.sha256 || result.kernelTestSha256 !== result.repeat.kernelTestSha256)) {
        reasons.push(`${arm}: nondeterministic SHA-256 across repeats`);
      }
      if (result && result.repeat && ["raw", "gzip", "br"].some(key => result[key] !== result.repeat[key])) {
        reasons.push(`${arm}: byte counts differ across repeats`);
      }
    }
    trialIssues.push(...reasons);
    audit[arm] = { status: reasons.length ? "disqualified" : "pending", reasons };
  }
  const baseline = results?.none;
  const baselineIssues = checkIssues("none", baseline, requireChecks);
  if (baseline) baselineIssues.push(...opcodeIssues("none", "none", baseline.opcodes));
  if (repeat) baselineIssues.push(...checkIssues("none repeat", baseline?.repeat, requireChecks));
  if (baseline?.repeat) baselineIssues.push(...opcodeIssues("none repeat", "none", baseline.repeat.opcodes));
  audit.none.reasons.push(...baselineIssues);
  trialIssues.push(...baselineIssues);

  const qualified = [];
  for (const arm of ARMS.slice(1)) {
    const candidate = results?.[arm];
    const entry = audit[arm];
    if (candidate) {
      entry.reasons.push(...opcodeIssues(arm, arm, candidate.opcodes));
      entry.reasons.push(...checkIssues(arm, candidate, requireChecks));
      entry.reasons.push(...perfIssues(arm, candidate.perf, requirePerf !== false));
      if (repeat && candidate.repeat) {
        const label = `${arm} repeat`;
        entry.reasons.push(...opcodeIssues(label, arm, candidate.repeat.opcodes));
        entry.reasons.push(...checkIssues(label, candidate.repeat, requireChecks));
        entry.reasons.push(...perfIssues(label, candidate.repeat.perf, false));
      }
      if ((candidate.engineSupportUnchanged !== true || candidate.repeat?.engineSupportUnchanged === false) &&
          acceptRaisedFloor !== true) {
        entry.reasons.push(`${arm}: unchanged engine support or owner acceptance of a raised floor is required`);
      }
      if (byteCount(baseline?.gzip) && byteCount(candidate.gzip)) {
        entry.gzipSaving = baseline.gzip - candidate.gzip;
        if (entry.gzipSaving < minSavingBytes) {
          entry.reasons.push(`${arm}: gzip-9 saving ${entry.gzipSaving} B is below ${minSavingBytes} B`);
        }
      }
      if (byteCount(baseline?.br) && byteCount(candidate.br) && candidate.br > baseline.br) {
        entry.reasons.push(`${arm}: Brotli-11 regression (+${candidate.br - baseline.br} B)`);
      }
    }
    if (entry.reasons.length) entry.status = "disqualified";
    else if (trialIssues.length) {
      entry.status = "blocked";
      entry.reasons.push(`${arm}: trial evidence failed`);
    } else qualified.push(arm);
  }

  audit.none.status = audit.none.reasons.length ? "disqualified" : "baseline";
  qualified.sort((a, b) => TARGET_FEATURES[a].length - TARGET_FEATURES[b].length ||
    audit[b].gzipSaving - audit[a].gzipSaving || ARMS.indexOf(a) - ARMS.indexOf(b));
  const winner = qualified[0] ?? "stop";
  for (const arm of qualified) {
    audit[arm].status = arm === winner ? "winner" : "outranked";
    if (arm === winner) continue;
    const criterion = TARGET_FEATURES[arm].length !== TARGET_FEATURES[winner].length ? "smaller feature subset" :
      audit[arm].gzipSaving !== audit[winner].gzipSaving ? "larger gzip-9 saving" : "stable arm order";
    audit[arm].reasons.push(`${arm}: ${winner} ranked first by ${criterion}`);
  }
  const reasons = [...new Set([...trialIssues, ...ARMS.slice(1).flatMap(arm => audit[arm].reasons)])];
  return { winner, reasons, audit };
}

export function postLinkCore(bytes, wasmOpt, { optimize, validate } = {}) {
  if (typeof optimize !== "function" || typeof validate !== "function") {
    throw new TypeError("postLink requires synchronous optimize and validate hooks");
  }
  const before = auditOpcodes(bytes);
  const { wasm, stats } = stripPanicData(Buffer.from(bytes), stubbed =>
    Buffer.from(optimize(stubbed, [...ABORT_PASSES, ...wasmOpt.args])));
  const opcodes = auditOpcodes(wasm);
  const valid = validate(Buffer.from(wasm), wasmOpt.features);
  if (valid === false) throw new Error("tool validation failed");
  if (valid !== undefined && valid !== true) throw new TypeError("validate must return a boolean or undefined");
  return { bytes: wasm, before, opcodes, relocationProof: { status: "ok", stats }, toolValidation: true };
}

// exec has a spawn-style return value. postLink(spec) supplies linked bytes
// (still containing relocations) and synchronous optimize/validate callbacks.
// check receives both proved artifacts and returns stackStress, paired perf
// and engineSupportUnchanged for the arm or repeat.
export async function runFeatureTrial({
  exec, postLink, check, repeat = false, outDir, ...opts
} = {}) {
  if (typeof exec !== "function" || typeof postLink !== "function") {
    throw new TypeError("runFeatureTrial requires injected exec and postLink functions");
  }
  if (check !== undefined && typeof check !== "function") throw new TypeError("check must be a function");
  if (outDir !== undefined) throw new Error("runFeatureTrial assigns separate output directories");
  const results = {};
  for (const arm of ARMS) {
    for (let run = 1; run <= (repeat ? 2 : 1); run++) {
      const plan = buildArmSpec(arm, { ...opts, outDir: `tmp/size-c1-${arm}/run-${run}` });
      const cores = {};
      let record;
      try {
        for (const component of KERNELS) {
          const spec = plan.components[component];
          try {
            const { status, error, stdout, stderr } = await exec(spec.command, spec.args, spec);
            if (error) throw error;
            if (status !== 0) throw new Error(`build failed (status ${status}) ${stderr || stdout || ""}`.trimEnd());
            const { bytes, optimize, validate } = await postLink(spec);
            cores[component] = postLinkCore(bytes, spec.wasmOpt, { optimize, validate });
          } catch (error) {
            throw new Error(`${component}: ${error.message}`, { cause: error });
          }
        }
        const kernel = cores.kernel;
        const kernelTest = cores["kernel-test"];
        const artifact = measureArtifact(kernel.bytes);
        const kernelTestSha256 = sha256(kernelTest.bytes);
        const { stackStress, perf, engineSupportUnchanged } = await check?.({
          kernel: Buffer.from(kernel.bytes), kernelTest: Buffer.from(kernelTest.bytes),
        }, { arm, run }) ?? {};
        record = {
          ...artifact, kernelTestSha256, stackStress, perf, engineSupportUnchanged,
          relocationProof: {
            status: "ok", kernel: kernel.relocationProof.stats, kernelTest: kernelTest.relocationProof.stats,
          },
          toolValidation: kernel.toolValidation && kernelTest.toolValidation,
          opcodes: kernel.opcodes, beforeOpcodes: kernel.before,
          kernelTestOpcodes: kernelTest.opcodes, kernelTestBeforeOpcodes: kernelTest.before,
        };
      } catch (error) {
        record = { error: error.message };
      }
      if (run === 1) results[arm] = record;
      else results[arm].repeat = record;
    }
  }
  return { ...evaluateFeatureTrial(results, opts), results };
}

async function fixture() {
  const header = Buffer.from(PROBE_HEADER, "hex");
  const core = Buffer.concat([header, Buffer.from([10, 1, 0, 11, 1, 0])]);
  const custom = (name, payload) => Buffer.from([0, 1 + name.length + payload.length, name.length, ...Buffer.from(name), ...payload]);
  const linked = Buffer.concat([core, custom("linking", [2, 8, 1, 0]), custom("reloc.CODE", [0, 0]), custom("reloc.DATA", [1, 0])]);
  const trial = await runFeatureTrial({
    env: {}, repeat: true,
    exec: () => ({ status: 0 }),
    postLink: () => ({ bytes: linked, optimize: () => core, validate: bytes => WebAssembly.validate(bytes) }),
    check: () => ({ stackStress: true, perf: { M1: 0, M4: 0 }, engineSupportUnchanged: true }),
  });
  assert.equal(trial.winner, "stop");
  for (const arm of ARMS) {
    assert.equal(trial.results[arm].repeat.sha256, trial.results[arm].sha256);
    assert.equal(trial.results[arm].relocationProof.status, "ok");
  }
  assert.ok(trial.audit.both.reasons.includes("both: no emitted tail-call opcodes"));
  console.log("feature trial fixture passed");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const args = process.argv.slice(2);
  try {
    if (args.length === 1 && args[0] === "--plan") {
      console.log(JSON.stringify(ARMS.map(arm => buildArmSpec(arm, { env: {} })), null, 2));
    } else if (args.length === 1 && args[0] === "--probe") {
      console.log(JSON.stringify(probeFeatures(), null, 2));
    } else if (args.length === 1 && args[0] === "--fixture") {
      await fixture();
    } else if (args.length === 2 && args[0] === "--evaluate") {
      const results = JSON.parse(readFileSync(args[1] === "-" ? 0 : args[1], "utf8"));
      console.log(JSON.stringify(evaluateFeatureTrial(results), null, 2));
    } else {
      throw new Error("Usage: node tools/size-trials/features.mjs --plan|--probe|--fixture|--evaluate <json>");
    }
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
