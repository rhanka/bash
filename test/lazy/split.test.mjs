import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync,
  writeFileSync } from "node:fs";
import { dirname, join, sep } from "node:path";
import { test } from "node:test";
import { components, markerText, pins, repoRoot, sha256, splitPin, toolDir } from "../../tools/lib.mjs";
import { splitFeatures, splitModules } from "../../tools/lazy/split.mjs";
import { resolveStageDir } from "../../tools/lazy/stage.mjs";

const header = "0061736d01000000";
const type = "010401600000"; // () -> ()
const namedWasm = Buffer.from(header + type + "030302000005030100010a070202000b02000b"
  + "0010046e616d650109020002663001026631", "hex");
const primary = Buffer.from(header + "040401700002050301000107050101740100", "hex");
const secondary = (slot) => Buffer.from(header + type + "020f01077072696d617279017401700002"
  + `0302010009070100410${slot}0b01000a040102000b`, "hex");
const groups = [{ name: "m-jq", labels: ["f0"] }, { name: "m-yq", labels: ["f1"] }];
const allowedImports = Object.fromEntries(groups.map(({ name }) => [name, [{ name: "t", kind: "table" }]]));
const flags = [
  "--mvp-features", "--enable-mutable-globals", "--enable-sign-ext", "--enable-bulk-memory",
  "--enable-nontrapping-float-to-int", "--enable-reference-types",
];

function context(t) {
  const root = mkdtempSync(resolveStageDir("tmp/lot3c-fixture-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  return { namedWasm, groups, allowedImports, stageDirectory: join(root, "stage"), toolDirectory: join(root, "tools") };
}

function install(pin, directory, contents = "fixture executable\n") {
  const location = toolDir(pin, directory);
  const binary = join(location, pin.bin);
  mkdirSync(dirname(binary), { recursive: true });
  writeFileSync(binary, contents, { mode: 0o700 });
  writeFileSync(join(location, ".verified"), markerText(pin, sha256(contents)));
  return binary;
}

function outputs(stage) {
  writeFileSync(join(stage, "primary.wasm"), primary);
  writeFileSync(join(stage, "primary.wasm.symbols"), "");
  writeFileSync(join(stage, "primary.wasm.placeholders"), "table 0\n0:f0\n1:f1\n");
  for (const [slot, { name, labels: [label] }] of groups.entries()) {
    writeFileSync(join(stage, `${name}.wasm`), secondary(slot));
    writeFileSync(join(stage, `${name}.wasm.symbols`), `0:${label}\n`);
  }
}

test("runs v132 flags and pinned validation inside a clean child of the pilot stage", (t) => {
  const input = context(t);
  const splitter = install(splitPin(), input.toolDirectory);
  const validator = install(pins().find(({ name }) => name === "wasm-tools"), input.toolDirectory);
  const features = components().kernel.wasmOpt.features;
  const calls = [];
  let nextValidation;
  const runner = (bin, args, { cwd, env }) => {
    calls.push(cwd);
    assert.equal(env.TMPDIR, cwd);
    assert.equal(dirname(cwd), input.stageDirectory);
    if (bin === splitter) {
      nextValidation = 0;
      assert.deepEqual(readdirSync(cwd).sort(), ["groups.txt", "named.wasm"]);
      assert.deepEqual(args, [
        join(cwd, "named.wasm"), "--multi-split", "--manifest", join(cwd, "groups.txt"),
        "--out-prefix", cwd + sep, "--output", join(cwd, "primary.wasm"),
        "--no-placeholders", "--placeholdermap", "--symbolmap", ...flags,
      ]);
      assert.equal(readFileSync(join(cwd, "groups.txt"), "utf8"), "m-jq\nf0\n\nm-yq\nf1\n");
      assert.deepEqual(readFileSync(join(cwd, "named.wasm")), namedWasm);
      outputs(cwd);
    } else {
      assert.equal(bin, validator);
      assert.deepEqual(args, ["validate", "--features", features,
        join(cwd, ["primary.wasm", "m-jq.wasm", "m-yq.wasm"][nextValidation++])]);
    }
    return { status: 0 };
  };
  const first = splitModules({ ...input, runner });
  const again = splitModules({ ...input, runner });
  assert.equal(calls.length, 8);
  assert.notEqual(first.stage, again.stage);
  assert.deepEqual(first.audit, again.audit);
  for (const name of readdirSync(first.stage)) {
    assert.deepEqual(readFileSync(join(first.stage, name)), readFileSync(join(again.stage, name)));
  }
});

test("derives the flags and rejects mismatched feature configuration", () => {
  const { wasmOpt } = components().kernel;
  assert.deepEqual(splitFeatures(), { flags, features: wasmOpt.features });
  assert.throws(() => splitFeatures({ ...wasmOpt, features: "mvp" }), /feature mismatch/);
  assert.throws(() => splitFeatures({ ...wasmOpt, args: [...wasmOpt.args, "--enable-gc"] }), /unsupported splitter feature/);
});

test("rejects missing, duplicate, unknown and empty input groups before invoking the splitter", (t) => {
  const input = context(t);
  const runner = () => assert.fail("should reject input before invoking any tool");
  for (const [requested, message] of [
    [[{ name: "m-jq", labels: ["f0"] }], /missing group m-yq/],
    [[groups[0], groups[0]], /duplicate group m-jq/],
    [[groups[0], { name: "m-awk", labels: ["f1"] }], /unexpected group m-awk/],
    [[groups[0], { name: "m-yq", labels: [] }], /empty group m-yq/],
    [[groups[0], { name: "m-yq", labels: ["f0"] }], /duplicate label f0/],
  ]) assert.throws(() => splitModules({ ...input, groups: requested, runner }), message);
});

test("requires verified binaries and never resolves a splitter from PATH", (t) => {
  const input = context(t);
  const path = dirname(input.toolDirectory);
  writeFileSync(join(path, "wasm-split"), "fixture executable\n", { mode: 0o700 });
  const oldPath = process.env.PATH;
  process.env.PATH = path;
  try {
    const runner = () => assert.fail("unverified executable was used");
    assert.throws(() => splitModules({ ...input, runner }), /missing \.verified.*binaryen-split/);
    const binary = install(splitPin(), input.toolDirectory);
    assert.throws(() => splitModules({ ...input, runner, requireWasmTools: true }), /missing \.verified.*wasm-tools/);
    writeFileSync(binary, "changed fixture\n");
    assert.throws(() => splitModules({ ...input, runner }), /does not match the hash recorded/);
    assert.equal(lstatSync(input.stageDirectory, { throwIfNoEntry: false }), undefined);
  } finally {
    if (oldPath === undefined) delete process.env.PATH;
    else process.env.PATH = oldPath;
  }
});

test("rejects skipped outputs, unexpected groups, links, warnings and failed commands", (t) => {
  const input = context(t);
  install(splitPin(), input.toolDirectory);
  const cases = [
    [() => ({ status: 0 }), /skipped splitter outputs:.*m-jq/],
    [(stage) => {
      outputs(stage);
      writeFileSync(join(stage, "m-awk.wasm"), primary);
      return { status: 0 };
    }, /unexpected splitter output: m-awk/],
    [(stage) => {
      outputs(stage);
      rmSync(join(stage, "primary.wasm"));
      symlinkSync(join(stage, "named.wasm"), join(stage, "primary.wasm"));
      return { status: 0 };
    }, /expected a regular staged file/],
    [() => ({ status: 0, stderr: "warning: skipped group m-yq" }), /emitted diagnostics: warning/],
    [() => ({ status: 0, stdout: "warning: function does not exist" }), /emitted diagnostics: warning/],
    [() => ({ status: 2, stderr: "failed" }), /wasm-split failed \(2\): failed/],
    [() => ({ status: null, signal: "SIGTERM" }), /wasm-split failed \(SIGTERM\)/],
  ];
  for (const [run, message] of cases) {
    assert.throws(() => splitModules({ ...input, runner: (_, __, { cwd }) => run(cwd) }), message);
    assert.deepEqual(readdirSync(input.stageDirectory), []);
  }
});

test("rejects pinned wasm-tools validation failure and cleans up staging", (t) => {
  const input = context(t);
  const splitter = install(splitPin(), input.toolDirectory);
  install(pins().find(({ name }) => name === "wasm-tools"), input.toolDirectory);
  const runner = (bin, _, { cwd }) => {
    if (bin !== splitter) return { status: 1, stderr: "invalid feature" };
    outputs(cwd);
    return { status: 0 };
  };
  assert.throws(() => splitModules({ ...input, runner }), /wasm-tools validate .*primary\.wasm.*invalid feature/);
  assert.deepEqual(readdirSync(input.stageDirectory), []);
});

test("still audits the binary and slot map when the optional validator is absent", (t) => {
  const input = context(t);
  const splitter = install(splitPin(), input.toolDirectory);
  const runner = (bin, _, { cwd }) => {
    assert.equal(bin, splitter);
    outputs(cwd);
    return { status: 0 };
  };
  assert.equal(splitModules({ ...input, runner }).audit.length, 3);
});

test("CI keeps pilot smoke and rejects extra or unknown arguments", (t) => {
  const { toolDirectory } = context(t);
  const fixtureRoot = dirname(toolDirectory);
  mkdirSync(join(fixtureRoot, "tools", "lazy"), { recursive: true });
  for (const path of [
    "tools/lazy/ci.mjs", "tools/lazy/groups.mjs", "tools/lazy/smoke.mjs", "tools/lazy/stage.mjs",
    "tools/lib.mjs", "tools/pins.json",
  ]) {
    copyFileSync(join(repoRoot, path), join(fixtureRoot, path));
  }
  writeFileSync(join(fixtureRoot, "package.json"), '{"files":[]}\n');
  install(splitPin(), toolDirectory, `#!${process.execPath}
if (process.argv[2] === "--version") console.log("wasm-split version 132");
else if (process.argv[2] === "--help") console.log(
  "--multi-split --manifest --out-prefix --placeholdermap --no-placeholders --symbolmap --output");
else process.exitCode = 1;
`);
  const ci = (...args) => spawnSync(process.execPath, ["tools/lazy/ci.mjs", ...args], {
    cwd: fixtureRoot, encoding: "utf8", env: { ...process.env, SENTROPIC_TOOLS_DIR: toolDirectory },
  });
  const smoke = ci("--mode=pilot-smoke");
  assert.equal(smoke.status, 0, smoke.stderr);
  assert.equal(smoke.stdout.trim(), "wasm-split version 132: pilot staging is clean and default release bytes are unchanged");
  for (const args of [[], ["--mode=unknown"], ["--mode=pilot-smoke", "extra"], ["--mode=split-fixture", "extra"]]) {
    const rejected = ci(...args);
    assert.equal(rejected.status, 1);
    assert.match(rejected.stderr, /^Usage:/);
  }
});
