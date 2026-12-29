// Lot A0. The command line plans and evaluates trials without running build tools.
import assert from "node:assert/strict";
import { lstatSync, readFileSync, realpathSync, statSync } from "node:fs";
import { isAbsolute, join, relative, resolve, sep } from "node:path";
import { pathToFileURL } from "node:url";
import { brotliCompressSync, constants, gzipSync } from "node:zlib";
import { repoRoot, sha256 } from "../lib.mjs";
import { ABORT_PASSES, stripPanicData } from "../strip-panic-relocs.mjs";

export const ARMS = Object.freeze(["plain", "rebuild", "abort"]);
const target = "wasm32-wasip2";
const crate = "sentropic-bash-kernel";
const toolchainPin = "1.96.0";

function checkArm(arm) {
  if (!ARMS.includes(arm)) throw new Error(`unknown standard library arm: ${arm}`);
}

function isolatedTarget(root, directory) {
  if (typeof directory !== "string" || !directory) throw new TypeError("outDir must be a path");
  const targetDir = resolve(root, directory);
  const fromTmp = relative(join(root, "tmp"), targetDir);
  if (!fromTmp || fromTmp === ".." || fromTmp.startsWith(`..${sep}`) || isAbsolute(fromTmp)) {
    throw new Error(`outDir must be strictly under the repository tmp directory: ${targetDir}`);
  }
  if (["refs", "bench-engines"].includes(fromTmp.split(sep)[0])) {
    throw new Error(`outDir must be isolated from shared scratch directories: ${targetDir}`);
  }
  // A symlink could redirect Cargo into a different arm, dist, or another worktree.
  let current = root;
  for (const part of relative(root, targetDir).split(sep)) {
    current = join(current, part);
    const entry = lstatSync(current, { throwIfNoEntry: false });
    if (!entry) break;
    if (!entry.isDirectory()) throw new Error(`invalid outDir component: ${current}`);
  }
  return targetDir;
}

export function buildArmSpec(arm, {
  root = repoRoot, outDir = `tmp/size-a-${arm}`, toolchain = toolchainPin,
  kernelTest = false, env = process.env,
} = {}) {
  checkArm(arm);
  if (typeof toolchain !== "string" || !/^(?:\d+\.\d+\.\d+|nightly-\d{4}-\d{2}-\d{2})$/.test(toolchain)) {
    throw new Error(`toolchain must be pinned to a Rust release or dated nightly: ${toolchain}`);
  }
  if (typeof root !== "string" || !root) throw new TypeError("root must be a directory path");
  root = realpathSync(root);
  if (!statSync(root).isDirectory() || /\s/.test(root)) {
    throw new Error(`root must be a directory without whitespace for RUSTFLAGS: ${root}`);
  }

  const targetDir = isolatedTarget(root, outDir);
  const flags = [
    "-C link-self-contained=no",
    "-C link-arg=--no-entry",
    "-C link-arg=--skip-wit-component",
    `--remap-path-prefix=${root}=.`,
    "-C link-arg=--emit-relocs",
  ];
  if (arm === "abort") flags.push("-Zunstable-options", "-Cpanic=immediate-abort");
  const args = [`+${toolchain}`, "build", "--release", "--locked", "--offline", "--target", target, "-p", crate];
  if (kernelTest) args.push("--features", "test-commands");
  if (arm !== "plain") args.push("-Z", "build-std=core,alloc");
  args.push("-vv");

  return {
    arm, command: "cargo", args, cwd: root, targetDir, flags,
    artifactPath: join(targetDir, target, "release", "sentropic_bash_kernel.wasm"),
    env: {
      ...env, LC_ALL: "C", TZ: "UTC", CARGO_TARGET_DIR: targetDir, RUSTFLAGS: flags.join(" "),
      CARGO_ENCODED_RUSTFLAGS: undefined, RUSTC_BOOTSTRAP: arm === "plain" ? undefined : "1",
    },
  };
}

export function analyzeCompileLog(log, arm) {
  checkArm(arm);
  const reasons = [];
  const std = { core: [], alloc: [] };
  let invocations = 0;
  for (const line of log.replace(/\x1b\[[\d;]*m/g, "").split(/\r?\n/)) {
    const command = line.match(/^\s*Running `([^`]+)`/)?.[1];
    if (!command) continue;
    const tokens = command.match(/(?:[^\s"']|"[^"]*"|'[^']*')+/g) ?? [];
    const args = tokens.map(token => token.replace(/["']/g, ""));
    const rustc = args.findIndex(arg => !/^\w+=/.test(arg) && /(?:^|[/\\])rustc(?:\.exe)?$/.test(arg));
    if (rustc < 0) continue;
    const targetFlag = args.indexOf("--target", rustc + 1);
    if (targetFlag < 0 || args[targetFlag + 1] !== target) continue;
    invocations++;
    const crateName = args.indexOf("--crate-name", rustc + 1);
    const name = crateName < 0 ? "rustc invocation" : args[crateName + 1];
    const codegen = [];
    for (let i = rustc + 1; i < args.length; i++) {
      if (args[i] === "-C" || args[i] === "--codegen") codegen.push(args[++i] ?? "");
      else if (args[i].startsWith("-C")) codegen.push(args[i].slice(2).replace(/^=/, ""));
      else if (args[i].startsWith("--codegen=")) codegen.push(args[i].slice(10));
    }
    const panic = codegen.filter(option => option.startsWith("panic="));
    const effectivePanic = panic.at(-1);
    const cargoAbortOverride = arm === "abort" && panic.length === 2 &&
      panic[0] === "panic=abort" && effectivePanic === "panic=immediate-abort";
    if (panic.length > 1 && !cargoAbortOverride) {
      reasons.push(`duplicate panic strategy in ${name}: ${panic.join(", ")}`);
    }
    if (arm === "abort" && effectivePanic !== "panic=immediate-abort") {
      reasons.push(`${name}: expected panic=immediate-abort, found ${effectivePanic ?? "no panic strategy"}`);
    } else if (arm !== "abort" && effectivePanic === "panic=immediate-abort") {
      reasons.push(`${name}: unexpected panic=immediate-abort for ${arm}`);
    }
    if (Object.hasOwn(std, name)) {
      std[name].push(codegen.filter(option => option.startsWith("opt-level=")).at(-1));
    }
  }
  if (!invocations) reasons.push("no verbose rustc invocations");
  if (arm !== "plain") {
    for (const [name, levels] of Object.entries(std)) {
      if (!levels.length || levels.some(level => level !== "opt-level=z")) {
        reasons.push(`${name} was not compiled with opt-level=z`);
      }
    }
  }
  return { ok: reasons.length === 0, reasons };
}

export function measureArtifact(bytes) {
  if (!ArrayBuffer.isView(bytes)) throw new TypeError("artifact must be a byte view");
  return {
    raw: bytes.byteLength,
    sha256: sha256(bytes),
    gzip: gzipSync(bytes, { level: 9 }).length,
    br: brotliCompressSync(bytes, { params: { [constants.BROTLI_PARAM_QUALITY]: 11 } }).length,
  };
}

// Both hooks are synchronous. optimize returns Wasm bytes and validate throws on
// failure. Callers can extend this core step with graph and runtime checks.
export function postLinkCore(bytes, { optimize, validate, kernelTest = false } = {}) {
  const { components } = JSON.parse(readFileSync(join(repoRoot, "tools/components.json"), "utf8"));
  const { args, features } = components[kernelTest ? "kernel-test" : "kernel"].wasmOpt;
  const { wasm, stats } = stripPanicData(bytes, stubbed => optimize(stubbed, [...ABORT_PASSES, ...args]));
  validate(wasm, features);
  return { bytes: wasm, relocationProof: { status: "ok", stats } };
}

const stop = reasons => ({ winner: "stop", reasons });
const byteCount = value => Number.isSafeInteger(value) && value >= 0;
const regressionFlags = ["trap", "poison", "stack", "limit"];

function runIssues(arm, result) {
  const reasons = [];
  if (result.relocationProof?.status !== "ok") {
    const detail = result.relocationProof?.reason ?? "proof status is missing or failed";
    reasons.push(`${arm}: relocation proof failed (${detail})`);
  }
  if (!/^[0-9a-f]{64}$/.test(result.sha256 ?? "")) reasons.push(`${arm}: missing or invalid SHA-256`);
  if (!byteCount(result.gzip) || !byteCount(result.br)) reasons.push(`${arm}: missing or invalid compressed byte counts`);
  return reasons;
}

function regressions(arm, result) {
  return regressionFlags.filter(flag => result.regressions?.[flag] || result.repeat?.regressions?.[flag])
    .map(flag => `${arm}: ${flag} regression`);
}

// Results are keyed by arm. Each record contains measurements, relocationProof,
// optional regression flags and an optional repeat record with the same fields.
export function evaluateTrial(results, { minSavingBytes = 5000, abortMarginBytes = 1000 } = {}) {
  if (!byteCount(minSavingBytes) || !byteCount(abortMarginBytes)) {
    throw new Error("trial thresholds must be nonnegative integer byte counts");
  }
  const reasons = [];
  const hasRepeat = ARMS.some(arm => results?.[arm]?.repeat !== undefined);
  for (const arm of ARMS) {
    const result = results?.[arm];
    if (!result) {
      reasons.push(`${arm}: missing arm result`);
      continue;
    }
    reasons.push(...runIssues(arm, result));
    if (hasRepeat) {
      if (!result.repeat) {
        reasons.push(`${arm}: missing repeat result`);
        continue;
      }
      reasons.push(...runIssues(`${arm} repeat`, result.repeat));
      if (result.sha256 !== result.repeat.sha256) reasons.push(`${arm}: nondeterministic SHA-256`);
    }
  }
  if (reasons.length) return stop(reasons);
  const { plain, rebuild, abort } = results;
  const baselineRegressions = regressions("plain", plain);
  if (baselineRegressions.length) return stop(baselineRegressions);

  const qualified = {};
  for (const arm of ["rebuild", "abort"]) {
    const candidate = results[arm];
    const saving = plain.gzip - candidate.gzip;
    const issues = regressions(arm, candidate);
    if (saving < minSavingBytes) issues.push(`${arm}: gzip-9 saving ${saving} B is below ${minSavingBytes} B`);
    if (candidate.br > plain.br) issues.push(`${arm}: Brotli-11 regression (+${candidate.br - plain.br} B)`);
    qualified[arm] = issues.length === 0;
    reasons.push(...issues);
  }
  if (qualified.rebuild && (!qualified.abort || abort.gzip >= rebuild.gzip ||
      rebuild.gzip - abort.gzip < abortMarginBytes)) {
    return { winner: "rebuild", reasons: [] };
  }
  return qualified.abort ? { winner: "abort", reasons: [] } : stop(reasons);
}

// exec(command, args, { cwd, env }) returns a spawn-style result. postLink(spec)
// consumes spec.artifactPath and returns { bytes, relocationProof, regressions? }.
export async function runStdTrial({ exec, postLink, repeat = false, outDir, ...opts } = {}) {
  if (typeof exec !== "function" || typeof postLink !== "function") {
    throw new TypeError("runStdTrial requires injected exec and postLink functions");
  }
  if (outDir !== undefined) throw new Error("runStdTrial assigns a separate outDir to each arm");

  const results = {};
  for (const arm of ARMS) {
    for (let run = 1; run <= (repeat ? 2 : 1); run++) {
      const outDir = `tmp/size-a-${arm}${run === 2 ? "/repeat" : ""}`;
      const spec = buildArmSpec(arm, { ...opts, outDir });
      const label = run === 2 ? `${arm} repeat` : arm;
      try {
        const { status, stdout = "", stderr = "", error } = await exec(spec.command, spec.args, spec);
        if (error) throw error;
        if (status !== 0) throw new Error(`Cargo build failed (status ${status})\n${stderr || stdout}`.trimEnd());
        const compile = analyzeCompileLog(`${stdout}\n${stderr}`, arm);
        if (!compile.ok) return { ...stop(compile.reasons.map(reason => `${label}: ${reason}`)), results };

        const { bytes, relocationProof, regressions } = await postLink(spec);
        if (relocationProof?.status !== "ok") {
          return { ...stop([`${label}: relocation proof failed (${relocationProof?.reason ?? "proof status is missing or failed"})`]), results };
        }
        const result = { ...measureArtifact(bytes), relocationProof, regressions };
        if (run === 1) results[arm] = result;
        else {
          results[arm].repeat = result;
          if (result.sha256 !== results[arm].sha256) {
            return { ...stop([`${arm}: nondeterministic SHA-256`]), results };
          }
        }
      } catch (error) {
        return { ...stop([`${label}: ${error.message}`]), results };
      }
    }
  }
  return { ...evaluateTrial(results, opts), results };
}

async function fixture() {
  const result = await runStdTrial({
    env: {},
    repeat: true,
    exec(_command, _args, { arm }) {
      const panic = arm === "abort" ? "immediate-abort" : "abort";
      const stderr = ["core", "alloc"].map(name =>
        `Running \`rustc --crate-name ${name} --target ${target} -C opt-level=z -C panic=${panic}\``).join("\n");
      return { status: 0, stderr };
    },
    postLink: () => ({ bytes: Buffer.from("std trial fixture"), relocationProof: { status: "ok" } }),
  });
  assert.deepEqual(result.reasons, [
    "rebuild: gzip-9 saving 0 B is below 5000 B",
    "abort: gzip-9 saving 0 B is below 5000 B",
  ]);
  console.log("std trial fixture passed");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const args = process.argv.slice(2);
  try {
    if (args.length === 1 && args[0] === "--plan") {
      console.log(JSON.stringify(ARMS.map(arm => buildArmSpec(arm, { env: {} })), null, 2));
    } else if (args.length === 1 && args[0] === "--fixture") {
      await fixture();
    } else if (args.length === 2 && args[0] === "--evaluate") {
      const results = JSON.parse(readFileSync(args[1], "utf8"));
      console.log(JSON.stringify(evaluateTrial(results), null, 2));
    } else {
      throw new Error("Usage: node tools/size-trials/std.mjs --plan|--fixture|--evaluate <json>");
    }
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
