import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync,
} from "node:fs";
import { dirname, join, relative, sep } from "node:path";
import test from "node:test";
import { components, repoRoot } from "../tools/lib.mjs";
import { ABORT_PASSES } from "../tools/strip-panic-relocs.mjs";
import {
  formatSummary, makePostLink, runCiTrial, scrubCargoEnv, validateOutDir,
} from "../tools/size-trials/ci-run.mjs";

const core = Buffer.from("0061736d010000000a01000b0100", "hex");
const custom = (name, payload) =>
  Buffer.from([0, 1 + name.length + payload.length, name.length, ...Buffer.from(name), ...payload]);
const linked = Buffer.concat([
  core, custom("linking", [2, 8, 1, 0]), custom("reloc.CODE", [0, 0]), custom("reloc.DATA", [1, 0]),
]);
const git = "81c839bc584c401c30a608460de734021135370f";
const runtimeReason = "missing runtime regression evidence (trap/poison/stack/limit checks not executed by core-only CI driver)";

function compileLog(arm) {
  const panic = arm === "abort" ? "immediate-abort" : "abort";
  return ["core", "alloc"].map(crate =>
    "Running `rustc --crate-name " + crate + " --target wasm32-wasip2 -C opt-level=z -C panic=" + panic + "`\n").join("");
}

function scratch(t) {
  mkdirSync(join(repoRoot, "tmp"), { recursive: true });
  const dir = mkdtempSync(join(repoRoot, "tmp", "size-trials-ci-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

test("scrubs Cargo and rustc overrides without mutating the input", () => {
  const env = {
    PATH: "/tools", CARGO_HOME: "/cargo", CARGO_PROFILE_DEV_DEBUG: "0",
    RUSTC_WRAPPER: "cache", RUSTC_WORKSPACE_WRAPPER: "workspace-cache",
    CARGO_BUILD_RUSTC_WRAPPER: "configured-cache", CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER: "configured-workspace-cache",
    RUSTC_BOOTSTRAP: "1", CARGO_BUILD_RUSTFLAGS: "-g", CARGO_ENCODED_RUSTFLAGS: "-g",
    CARGO_PROFILE_RELEASE_OPT_LEVEL: "3", CARGO_PROFILE_RELEASE_PANIC: "unwind",
  };
  const original = { ...env };
  assert.deepEqual(scrubCargoEnv(env), { PATH: "/tools", CARGO_HOME: "/cargo", CARGO_PROFILE_DEV_DEBUG: "0" });
  assert.deepEqual(env, original);
});

test("allows only real directories strictly inside tmp without parent traversal", t => {
  const dir = scratch(t);
  const target = join(dir, "real");
  mkdirSync(target);
  symlinkSync(target, join(dir, "alias"));
  symlinkSync(join(repoRoot, "dist"), join(dir, "outside"));
  writeFileSync(join(dir, "file"), "");
  assert.equal(validateOutDir("tmp/size-trials-out/a0"), join(repoRoot, "tmp/size-trials-out/a0"));
  assert.equal(validateOutDir(target, repoRoot), target);
  for (const path of ["dist/out", "tmp", "/outside", "tmp/../dist/out", "tmp/nested/../out"]) {
    assert.throws(() => validateOutDir(path, repoRoot), /tmp\/|parent components/);
  }
  for (const path of ["tmp/tools", "tmp/tools/nested"]) {
    assert.throws(() => validateOutDir(path, repoRoot), /outside shared scratch and tool directories/);
  }
  for (const path of [join(dir, "outside"), join(dir, "alias", "nested"), join(dir, "file")]) {
    assert.throws(() => validateOutDir(path, repoRoot), /real directory/);
  }
});

function toolStubs(calls, { validate = () => {}, optimized = () => core } = {}) {
  return {
    resolveTool: name => "/pinned/" + name,
    inspectImports(path) {
      calls.push(["imports", path]);
      return ['(import "[export]kernel" "[resource-new]shell" (func (type 0)))'];
    },
    runTool(command, args) {
      calls.push([command, args]);
      if (command === "git") {
        assert.deepEqual(args, ["rev-parse", "HEAD"]);
        return git + "\n";
      }
      if (command === "/pinned/binaryen") {
        assert.deepEqual(readFileSync(args.at(-3)), core);
        assert.equal(args.at(-2), "-o");
        writeFileSync(args.at(-1), optimized());
      } else {
        assert.equal(command, "/pinned/wasm-tools");
        assert.deepEqual(args.slice(0, 2), ["validate", "--features"]);
        assert.deepEqual(readFileSync(args.at(-1)), optimized());
        validate(args);
      }
    },
  };
}

for (const trial of ["a0", "c1"]) {
  test(`${trial} post-link verifies magic and imports, requires relocations, and propagates validation failure`, t => {
    const dir = scratch(t);
    const spec = { artifactPath: join(dir, "linked.wasm"), wasmOpt: components().kernel.wasmOpt };
    const calls = [];
    const opts = { trial, scratchDir: dir, ...toolStubs(calls) };
    const postLink = makePostLink(opts);

    writeFileSync(spec.artifactPath, Buffer.from("0061736d0d000100", "hex"));
    assert.throws(() => postLink(spec), /not a Wasm core module/);
    assert.deepEqual(calls, []);

    writeFileSync(spec.artifactPath, core);
    const foreignImport = makePostLink({ ...opts, inspectImports: () => ['(import "wasi" "clock")'] });
    assert.throws(() => foreignImport(spec), /foreign import.*wasi/);
    assert.deepEqual(calls, []);
    assert.throws(() => postLink(spec), /no linking section/);
    assert.deepEqual(calls.splice(0), [["imports", spec.artifactPath]]);

    writeFileSync(spec.artifactPath, linked);
    const brokenValidation = makePostLink({
      ...opts, ...toolStubs(calls, { validate() { throw new Error("tool validation failed"); } }),
    });
    assert.throws(() => brokenValidation(spec), /tool validation failed/);
    assert.deepEqual(calls.splice(0).map(([name]) => name), ["imports", "/pinned/binaryen", "/pinned/wasm-tools"]);

    const result = postLink(spec);
    assert.deepEqual(result.bytes, core);
    assert.equal(result.relocationProof.status, "ok");
    assert.deepEqual(calls[1][1].slice(0, -3), [...ABORT_PASSES, ...spec.wasmOpt.args]);
    assert.equal(calls[2][1][2], spec.wasmOpt.features);
    assert.deepEqual(readdirSync(dir), ["linked.wasm"]);
  });

  test(`${trial} records measurements, versions, and every arm's verbose log through a build stop`, async t => {
    const dir = scratch(t);
    const out = join(dir, "out");
    const stepSummary = join(dir, "step-summary.md");
    writeFileSync(stepSummary, "Previous step\n");
    const tools = [];
    const targets = new Set();
    const workDirs = new Set();
    const tail = "x".repeat(1988) + "\ninvalid op\n";
    const baseFeatures = components().kernel.wasmOpt.features;
    const result = await runCiTrial({
      trial, outDir: out,
      env: { GITHUB_STEP_SUMMARY: stepSummary, RUSTC_WRAPPER: "ambient", CARGO_PROFILE_RELEASE_DEBUG: "1" },
      ...toolStubs(tools, {
        validate(args) {
          if (args[2] === baseFeatures + ",tail-call") {
            throw Object.assign(new Error("tool validation failed"), { stderr: Buffer.from("discarded\n" + tail) });
          }
        },
      }),
      exec(command, args, spec) {
        assert.equal(command, "cargo");
        assert.equal(args[0], "+1.96.0");
        assert.ok(args.includes("-vv"));
        assert.ok(args.includes("--locked"));
        assert.ok(args.includes("--offline"));
        assert.equal(spec.env.LC_ALL, "C");
        assert.equal(spec.env.TZ, "UTC");
        assert.equal(spec.env.RUSTC_WRAPPER, undefined);
        assert.equal(spec.env.CARGO_PROFILE_RELEASE_DEBUG, undefined);
        const target = spec.env.CARGO_TARGET_DIR;
        const tmp = join(repoRoot, "tmp");
        const workName = relative(tmp, target).split(sep)[0];
        assert.match(workName, /^\.work-/);
        workDirs.add(join(tmp, workName));
        assert.ok(!target.startsWith(out + sep));
        assert.ok(!targets.has(target));
        for (const previous of targets) assert.ok(!existsSync(previous), `target survived: ${previous}`);
        targets.add(target);
        const action = spec.component ?? spec.arm;
        appendFileSync(spec.logFd, `direct log for ${action}\n`);
        mkdirSync(dirname(spec.artifactPath), { recursive: true });
        if (spec.arm === "rebuild") {
          return { status: 7, stdout: "cargo stdout\n", stderr: "cargo failed verbosely\n" };
        }
        writeFileSync(spec.artifactPath, linked);
        return { status: 0, stderr: compileLog(spec.arm) };
      },
    });

    const persisted = JSON.parse(readFileSync(join(out, "result.json"), "utf8"));
    assert.deepEqual(persisted, result);
    assert.equal(result.trial, trial);
    assert.equal(result.winner, "stop");
    assert.equal(result.verdict.winner, "stop");
    assert.equal(workDirs.size, 1);
    assert.ok(!existsSync([...workDirs][0]));
    assert.equal(result.node, process.version);
    assert.equal(result.zlib, process.versions.zlib);
    assert.equal(result.brotli, process.versions.brotli);
    assert.equal(result.git, git);
    assert.equal(result.toolchain, "1.96.0");
    const arms = trial === "a0" ? ["plain", "rebuild", "abort"] : ["none", "tail-call", "extended-const", "both"];
    assert.deepEqual(Object.keys(result.results), arms);
    assert.deepEqual(readdirSync(out).sort(), [
      "result.json", "summary.md", ...arms.map(arm => `${trial}-${arm}-vv.log`),
    ].sort());
    for (const arm of arms) {
      const log = readFileSync(join(out, result.logs[arm]), "utf8");
      if (arm === "rebuild") {
        assert.match(log, /cargo stdout\ncargo failed verbosely\n/);
        assert.match(result.results[arm].error, /Cargo build failed \(status 7\)/);
      } else if (arm === "tail-call") {
        assert.match(log, /direct log for kernel/);
        assert.equal(result.results[arm].error, "kernel: tool validation failed\n" + tail);
      } else {
        assert.match(log, /Running `rustc --crate-name core/);
        assert.equal(result.results[arm].raw, core.length);
        assert.match(result.results[arm].sha256, /^[a-f0-9]{64}$/);
        assert.equal(result.results[arm].relocationProof.status, "ok");
        if (trial === "c1") {
          assert.match(log, /direct log for kernel-test/);
          assert.equal(result.results[arm].toolValidation, true);
          assert.match(result.results[arm].kernelTestSha256, /^[a-f0-9]{64}$/);
        }
      }
    }
    const failedArm = trial === "a0" ? "rebuild" : "tail-call";
    assert.deepEqual(result.failures, [`${failedArm}: ${result.results[failedArm].error}`]);
    if (trial === "c1") {
      assert.equal(result.note, "no paired M1/M4 or browser X matrix yet; verdict stays stop until CI bench/browser evidence is attached");
      const validated = tools.filter(([name]) => name === "/pinned/wasm-tools").map(([, args]) => args[2]);
      assert.deepEqual(validated, [
        baseFeatures, baseFeatures,
        baseFeatures + ",tail-call",
        baseFeatures + ",extended-const", baseFeatures + ",extended-const",
        baseFeatures + ",tail-call,extended-const", baseFeatures + ",tail-call,extended-const",
      ]);
    }
    const summary = readFileSync(join(out, "summary.md"), "utf8");
    assert.equal(summary, formatSummary(result));
    assert.match(summary, /Verdict \*\*stop\*\*/);
    assert.match(summary, trial === "a0" ? /Cargo build failed/ : /tool validation failed.*invalid op/);
    assert.equal(readFileSync(stepSummary, "utf8"), "Previous step\n" + summary);
  });
}

test("A0 reports stop even when the raw size evaluation selects a winner", async t => {
  const dir = scratch(t);
  const out = join(dir, "out");
  const baseline = Buffer.concat([core, ...Array.from({ length: 192 }, (_, i) =>
    custom("component-type:fixture", createHash("sha256").update(String(i)).digest()))]);
  let arm;
  const result = await runCiTrial({
    trial: "a0", outDir: out, env: {},
    ...toolStubs([], { optimized: () => arm === "plain" ? baseline : core }),
    exec(_command, _args, spec) {
      arm = spec.arm;
      mkdirSync(dirname(spec.artifactPath), { recursive: true });
      writeFileSync(spec.artifactPath, linked);
      return { status: 0, stderr: compileLog(arm) };
    },
  });

  assert.deepEqual(result.failures, []);
  assert.deepEqual(result.sizeEvaluation, { winner: "rebuild", reasons: [] });
  assert.deepEqual(result.verdict, { winner: "stop", reasons: [runtimeReason] });
  assert.deepEqual(JSON.parse(readFileSync(join(out, "result.json"), "utf8")), result);
  const summary = readFileSync(join(out, "summary.md"), "utf8");
  assert.match(summary, /Verdict \*\*stop\*\*/);
  assert.ok(summary.includes(runtimeReason));
});

test("the CLI fails for one failed arm and succeeds for a clean measurement with a stop verdict", t => {
  const dir = scratch(t);
  const driver = join(repoRoot, "tools/size-trials/ci-run.mjs");
  // Intercept every external command in the child before it loads the driver.
  const preload = `data:text/javascript,${encodeURIComponent(`
    import assert from "node:assert/strict";
    import childProcess from "node:child_process";
    import { appendFileSync, mkdirSync, writeFileSync } from "node:fs";
    import { syncBuiltinESMExports } from "node:module";
    import { basename, dirname, join } from "node:path";
    childProcess.execFileSync = (command, args) => {
      switch (basename(command)) {
        case "git":
          assert.deepEqual(args, ["rev-parse", "HEAD"]);
          return ${JSON.stringify(git)};
        case "wasm-tools":
          assert.ok(["print", "validate"].includes(args[0]));
          return "";
        case "wasm-opt":
          assert.equal(args.at(-2), "-o");
          writeFileSync(args.at(-1), Buffer.from(${JSON.stringify(core.toString("hex"))}, "hex"));
          return "";
        default: throw new Error("unexpected command " + command);
      }
    };
    const logs = ${JSON.stringify(Object.fromEntries(["plain", "rebuild", "abort"].map(arm => [arm, compileLog(arm)])))};
    childProcess.spawnSync = (command, _args, { env, stdio }) => {
      assert.equal(command, "cargo");
      const arm = basename(env.CARGO_TARGET_DIR);
      if (arm === "rebuild" && process.env.SIZE_TRIAL_TEST_FAIL_REBUILD === "1") {
        return { error: Object.assign(new Error("simulated build failure"), { stderr: "captured diagnostic" }) };
      }
      const artifact = join(env.CARGO_TARGET_DIR, "wasm32-wasip2", "release", "sentropic_bash_kernel.wasm");
      mkdirSync(dirname(artifact), { recursive: true });
      writeFileSync(artifact, Buffer.from(${JSON.stringify(linked.toString("hex"))}, "hex"));
      appendFileSync(stdio[1], logs[arm]);
      return { status: 0 };
    };
    syncBuiltinESMExports();
  `)}`;
  for (const failure of [0, 1]) {
    const out = join(dir, `out-${failure}`);
    const stepSummary = join(dir, `step-summary-${failure}.md`);
    const child = spawnSync(process.execPath, ["--import", preload, driver, "--trial=a0", `--out=${out}`], {
      cwd: dir,
      env: { PATH: "", GITHUB_STEP_SUMMARY: stepSummary, SIZE_TRIAL_TEST_FAIL_REBUILD: String(failure) },
      encoding: "utf8",
    });
    assert.equal(child.status, failure, child.stderr);
    const result = JSON.parse(readFileSync(join(out, "result.json"), "utf8"));
    assert.deepEqual(result.failures, failure ? ["rebuild: simulated build failure\ncaptured diagnostic"] : []);
    assert.equal(result.winner, "stop");
    assert.equal(result.results.plain.raw, core.length);
    assert.equal(result.results.abort.raw, core.length);
    const summary = readFileSync(join(out, "summary.md"), "utf8");
    assert.equal(readFileSync(stepSummary, "utf8"), summary);
    assert.equal(child.stdout, summary);
  }
});

test("workflow runs only on manual dispatch and uses the pinned read-only jobs", () => {
  const yaml = readFileSync(join(repoRoot, ".github/workflows/size-trials.yml"), "utf8");
  assert.match(yaml, /^on:\n  workflow_dispatch:\n    inputs:\n      trial:\n        description: [^\n]+\n        type: choice\n        options: \[all, a0, c1\]\n        default: all\n\npermissions:\n  contents: read\n\njobs:/m);
  assert.deepEqual([...yaml.matchAll(/^  (trial-\w+):$/gm)].map(match => match[1]), ["trial-a0", "trial-c1"]);
  const jobs = yaml.split(/^  trial-(?:a0|c1):\n/m).slice(1);
  for (const [index, arm] of ["a0", "c1"].entries()) {
    const job = jobs[index];
    assert.match(job, new RegExp(`^    if: inputs\\.trial == 'all' \\|\\| inputs\\.trial == '${arm}'$`, "m"));
    assert.match(job, new RegExp(`^    runs-on: ubuntu-latest\\n    timeout-minutes: ${arm === "a0" ? 30 : 45}$`, "m"));
    assert.deepEqual([...job.matchAll(/- uses: (\S+)/g)].map(match => match[1]), [
      "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
      "actions/setup-node@949feb2413d6458794dcd2491c4babbbce0c15c1",
      "./.github/actions/rust",
      "./.github/actions/tools",
      "actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02",
    ]);
    assert.match(job, /persist-credentials: false/);
    assert.match(job, /node-version: 22\.22\.1/);
    assert.doesNotMatch(job, /^    (?:needs|permissions):/m);
    assert.ok(job.includes(`node tools/size-trials/ci-run.mjs --trial=${arm} --out=tmp/size-trials-out/${arm}`));
    const upload = job.match(/upload-artifact@[^\n]+\n        if: always\(\)\n        with:\n          name: size-trial-(\w+)\n          path: \|\n((?: {12}[^\n]+\n)+)          retention-days: 14/);
    assert.ok(upload);
    assert.equal(upload[1], arm);
    assert.deepEqual(upload[2].trim().split(/\n +/), ["json", "md", "log"].map(ext =>
      `tmp/size-trials-out/${arm}/*.${ext}`));
  }
  const a0Prep = jobs[0].split("- name: Measure A0")[0];
  assert.match(a0Prep, /rustup component add rust-src --toolchain 1\.96\.0/);
  assert.ok(a0Prep.includes('SYSROOT="$(rustc +1.96.0 --print sysroot)"'));
  assert.ok(a0Prep.includes('! -f "$SYSROOT/lib/rustlib/src/rust/library/Cargo.lock"'));
  assert.match(a0Prep, /::error::Missing rust-src library Cargo\.lock[^\n]*\n\s+exit 1/);
  assert.ok(a0Prep.includes('RUSTC_BOOTSTRAP=1 cargo +1.96.0 fetch --manifest-path "$SYSROOT/lib/rustlib/src/rust/library/Cargo.toml" --locked --target wasm32-wasip2'));
  assert.match(jobs[1], /node tools\/size-trials\/features\.mjs --probe \| node/);
  assert.ok(jobs[1].indexOf("features.mjs --probe") < jobs[1].indexOf("- name: Measure C1"));
  assert.match(jobs[1], /assert\.equal\(probe\.invalid, false,/);
  assert.match(jobs[1], /\["tail-call", "extended-const", "both"\]/);
  assert.match(jobs[1], /assert\.equal\(probe\[feature\], true,/);
});

test("the CLI plans both trials without tools on PATH and leaves output untouched", t => {
  const dir = scratch(t);
  const driver = join(repoRoot, "tools/size-trials/ci-run.mjs");
  const runPlan = (...args) => {
    const child = spawnSync(process.execPath, [driver, "--plan", ...args], {
      cwd: dir, env: { PATH: "" }, encoding: "utf8",
    });
    assert.equal(child.status, 0, child.stderr);
    return JSON.parse(child.stdout);
  };
  const plan = runPlan();
  assert.deepEqual(plan.map(trial => [trial.trial, trial.arms.length]), [["a0", 3], ["c1", 4]]);
  for (const trial of plan) {
    assert.equal(trial.toolchain, "1.96.0");
    for (const { builds } of trial.arms) {
      for (const { args } of builds) {
        assert.deepEqual(args.filter(arg => ["--locked", "--offline", "-vv"].includes(arg)),
          ["--locked", "--offline", "-vv"]);
      }
    }
  }
  const out = join(dir, "plan-output");
  const [c1] = runPlan("--trial=c1", `--out=${out}`);
  assert.equal(c1.outDir, out);
  assert.equal(c1.arms[0].builds.length, 2);
  assert.deepEqual(readdirSync(dir), []);
});
