// Measure the size-trial arms on the CI runner. Planning is read-only.
import { spawnSync } from "node:child_process";
import {
  appendFileSync, closeSync, lstatSync, mkdirSync, mkdtempSync, openSync,
  readFileSync, realpathSync, renameSync, rmSync, writeFileSync,
} from "node:fs";
import { isAbsolute, join, relative, resolve, sep } from "node:path";
import { pathToFileURL } from "node:url";
import { coreImports, foreignImports, repoRoot, run, sha256, toolBin, toolsDir } from "../lib.mjs";
import * as std from "./std.mjs";
import * as features from "./features.mjs";

const TOOLCHAIN = "1.96.0";
const CORE_MAGIC = "0061736d01000000";
const TRIALS = { a0: std, c1: features };
const A0_RUNTIME_REASON = "missing runtime regression evidence (trap/poison/stack/limit checks not executed by core-only CI driver)";
const C1_NOTE = "no paired M1/M4 or browser X matrix yet; verdict stays stop until CI bench/browser evidence is attached";

export function scrubCargoEnv(env) {
  const clean = { ...env };
  for (const key of [
    "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER",
    "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS", "RUSTC_BOOTSTRAP",
  ]) delete clean[key];
  for (const key of Object.keys(clean)) {
    if (key.startsWith("CARGO_PROFILE_RELEASE_")) delete clean[key];
  }
  return clean;
}

export function validateOutDir(outDir, root = repoRoot) {
  if (typeof outDir !== "string" || !outDir || outDir.split(sep).includes("..")) {
    throw new Error("outDir must be a path without parent components");
  }
  root = resolve(root);
  if (realpathSync(root) !== root || !lstatSync(root).isDirectory()) {
    throw new Error(`root must be a real directory: ${root}`);
  }
  const out = resolve(root, outDir);
  const local = relative(join(root, "tmp"), out);
  if (!local || local === ".." || local.startsWith(`..${sep}`) || isAbsolute(local)) {
    throw new Error(`outDir must be strictly inside repository tmp/: ${out}`);
  }
  if (["refs", "bench-engines", "tools"].includes(local.split(sep)[0])) {
    throw new Error(`outDir must be outside shared scratch and tool directories: ${out}`);
  }

  let current = root;
  for (const part of relative(root, out).split(sep)) {
    current = join(current, part);
    const entry = lstatSync(current, { throwIfNoEntry: false });
    if (!entry) break;
    if (!entry.isDirectory()) throw new Error(`outDir component must be a real directory: ${current}`);
  }
  return out;
}

function trialModule(trial) {
  if (!Object.hasOwn(TRIALS, trial)) throw new Error(`unknown size trial: ${trial}`);
  return TRIALS[trial];
}

export function makePostLink({
  trial, scratchDir, root = repoRoot, env = process.env,
  runTool = run, resolveTool = toolBin, inspectImports = coreImports,
}) {
  trialModule(trial);
  const tdir = toolsDir(root);
  const tool = name => resolveTool(name, tdir, root);
  const opts = { cwd: root, env: { ...env, LC_ALL: "C", TZ: "UTC" } };
  return spec => {
    if (!lstatSync(spec.artifactPath).isFile()) {
      throw new Error(`artifact must be a regular file: ${spec.artifactPath}`);
    }
    const bytes = readFileSync(spec.artifactPath);
    const magic = bytes.subarray(0, 8).toString("hex");
    if (magic !== CORE_MAGIC) throw new Error(`not a Wasm core module (magic ${magic})`);
    const imports = foreignImports(inspectImports(spec.artifactPath, tdir, root));
    if (imports.length) throw new Error(`foreign import: ${imports[0]}`);

    const work = mkdtempSync(join(scratchDir, "post-link-"));
    const stubbed = join(work, "stubbed.wasm");
    const optimized = join(work, "optimized.wasm");
    const hooks = {
      optimize(wasm, args) {
        writeFileSync(stubbed, wasm);
        rmSync(optimized, { force: true });
        runTool(tool("binaryen"), [...args, stubbed, "-o", optimized], opts);
        return readFileSync(optimized);
      },
      validate(wasm, allowedFeatures) {
        writeFileSync(optimized, wasm);
        runTool(tool("wasm-tools"), ["validate", "--features", allowedFeatures, optimized], opts);
      },
    };
    try {
      return trial === "a0" ? std.postLinkCore(bytes, hooks) : features.postLinkCore(bytes, spec.wasmOpt, hooks);
    } finally {
      rmSync(work, { recursive: true, force: true });
    }
  };
}

function buildSpecs(trial, arm, { root, work, env }) {
  const opts = { root, outDir: join(work, arm), toolchain: TOOLCHAIN, env };
  if (trial === "a0") return [std.buildArmSpec(arm, opts)];
  const { components } = features.buildArmSpec(arm, opts);
  return [components.kernel, components["kernel-test"]].map(spec => ({ ...spec, args: [...spec.args, "-vv"] }));
}

function runCargo(command, args, { cwd, env, logFd }) {
  return spawnSync(command, args, { cwd, env, stdio: ["ignore", logFd, logFd] });
}

function featureRecord([kernel, kernelTest]) {
  return {
    ...std.measureArtifact(kernel.bytes),
    kernelTestSha256: sha256(kernelTest.bytes),
    relocationProof: {
      status: "ok", kernel: kernel.relocationProof.stats, kernelTest: kernelTest.relocationProof.stats,
    },
    toolValidation: kernel.toolValidation && kernelTest.toolValidation,
    opcodes: kernel.opcodes,
    beforeOpcodes: kernel.before,
    kernelTestOpcodes: kernelTest.opcodes,
    kernelTestBeforeOpcodes: kernelTest.before,
  };
}

export function formatSummary(result) {
  const lines = [
    `# Size trial ${result.trial.toUpperCase()}`,
    "",
    `Verdict **${result.winner}**`,
    "",
    `Commit \`${result.git ?? "unavailable"}\` · Rust \`${result.toolchain}\` · Node \`${result.node}\` · zlib \`${result.zlib}\` · Brotli \`${result.brotli}\``,
    "",
    "| Arm | Raw (B) | gzip-9 (B) | Brotli-11 (B) | Cargo log |",
    "| --- | ---: | ---: | ---: | --- |",
  ];
  for (const arm of trialModule(result.trial).ARMS) {
    const item = result.results[arm] ?? {};
    lines.push(`| ${arm} | ${item.raw ?? "—"} | ${item.gzip ?? "—"} | ${item.br ?? "—"} | \`${result.logs[arm]}\` |`);
  }
  if (result.note) lines.push("", result.note);
  if (result.reasons.length) {
    lines.push("", "## Verdict details", "", ...result.reasons.map(reason => `- ${reason.replace(/\r?\n/g, " ")}`));
  }
  return lines.join("\n") + "\n";
}

export async function runCiTrial({
  trial, outDir, root = repoRoot, env = process.env,
  exec = runCargo, runTool = run, resolveTool = toolBin, inspectImports = coreImports,
} = {}) {
  const { ARMS } = trialModule(trial);
  root = resolve(root);
  const out = validateOutDir(outDir, root);
  mkdirSync(out, { recursive: true });
  const work = mkdtempSync(join(root, "tmp", ".work-"));
  try {
    validateOutDir(work, root);
    const clean = scrubCargoEnv(env);
    const postLink = makePostLink({ trial, scratchDir: work, root, env: clean, runTool, resolveTool, inspectImports });
    const results = {};
    const logs = {};
    const failures = [];
    let git = null;
    try {
      git = runTool("git", ["rev-parse", "HEAD"], { cwd: root, env: clean }).trim();
      if (!/^[a-f0-9]{40}$/.test(git)) throw new Error("git rev-parse HEAD did not return a commit SHA");
    } catch (error) {
      git = null;
      failures.push(`Git metadata: ${error.message}`);
    }

    for (const arm of ARMS) {
      const logName = `${trial}-${arm}-vv.log`;
      logs[arm] = logName;
      const logPath = join(work, logName);
      const logFd = openSync(logPath, "wx");
      let component;
      try {
        const specs = buildSpecs(trial, arm, { root, work, env: clean });
        const cores = [];
        for (const spec of specs) {
          component = spec.component;
          try {
            const built = await exec(spec.command, spec.args, { ...spec, logFd });
            // The real process streams both channels to the same descriptor.
            // Injected executors can return captured output instead.
            for (const chunk of [built.stdout, built.stderr]) {
              if (chunk?.length) appendFileSync(logFd, chunk);
            }
            if (built.error) throw built.error;
            if (built.status !== 0) throw new Error(`Cargo build failed (${built.signal ?? `status ${built.status}`})`);
            if (trial === "a0") {
              const compile = std.analyzeCompileLog(readFileSync(logPath, "utf8"), arm);
              if (!compile.ok) throw new Error(compile.reasons.join("\n"));
            }
            cores.push(postLink(spec));
          } finally {
            rmSync(spec.env.CARGO_TARGET_DIR, { recursive: true, force: true });
          }
        }
        results[arm] = trial === "a0"
          ? { ...std.measureArtifact(cores[0].bytes), relocationProof: cores[0].relocationProof }
          : featureRecord(cores);
      } catch (error) {
        const stderr = typeof error.stderr === "string" || Buffer.isBuffer(error.stderr)
          ? error.stderr.toString().slice(-2000) : "";
        const message = stderr ? `${error.message}\n${stderr}` : error.message;
        results[arm] = { error: component ? `${component}: ${message}` : message };
        failures.push(`${arm}: ${results[arm].error}`);
      } finally {
        closeSync(logFd);
        renameSync(logPath, join(out, logName));
      }
    }

    const a0 = trial === "a0";
    const evaluation = a0 ? std.evaluateTrial(results) : features.evaluateFeatureTrial(results);
    const verdict = {
      winner: "stop",
      reasons: [...new Set([...failures, ...(a0 ? [A0_RUNTIME_REASON] : []), ...evaluation.reasons])],
    };
    const result = {
      ...(a0 ? { sizeEvaluation: evaluation } : { audit: evaluation.audit, note: C1_NOTE }),
      verdict,
      ...verdict,
      trial, results, logs, failures, git, toolchain: TOOLCHAIN,
      node: process.version, zlib: process.versions.zlib, brotli: process.versions.brotli,
    };
    const summary = formatSummary(result);
    for (const [name, contents] of [
      ["result.json", JSON.stringify(result, null, 2) + "\n"],
      ["summary.md", summary],
    ]) {
      writeFileSync(join(work, name), contents, { flag: "wx" });
      renameSync(join(work, name), join(out, name));
    }
    if (env.GITHUB_STEP_SUMMARY) appendFileSync(env.GITHUB_STEP_SUMMARY, summary);
    return result;
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

async function main(args) {
  const usage = "Usage: node tools/size-trials/ci-run.mjs [--plan] [--trial=a0|c1] [--out=<dir>]";
  const options = new Map();
  for (const arg of args) {
    const match = /^(--plan)$|^(--trial|--out)=(.+)$/.exec(arg);
    if (!match || options.has(match[1] ?? match[2])) throw new Error(usage);
    options.set(match[1] ?? match[2], match[3]);
  }
  const trial = options.get("--trial");
  const outDir = options.get("--out");
  if (options.has("--plan")) {
    if (outDir && !trial) throw new Error(usage);
    const plan = (trial ? [trial] : Object.keys(TRIALS)).map(trial => {
      const { ARMS } = trialModule(trial);
      const out = validateOutDir(outDir ?? `tmp/size-trials-out/${trial}`);
      const work = validateOutDir("tmp/.work-PLAN", repoRoot);
      return {
        trial, outDir: out, toolchain: TOOLCHAIN,
        arms: ARMS.map(arm => ({ arm, builds: buildSpecs(trial, arm, { root: repoRoot, work, env: {} }) })),
      };
    });
    console.log(JSON.stringify(plan, null, 2));
    return;
  }
  if (!trial || !outDir) throw new Error(usage);
  const result = await runCiTrial({ trial, outDir });
  if (result.failures.length > 0) process.exitCode = 1;
  process.stdout.write(formatSummary(result));
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    await main(process.argv.slice(2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
