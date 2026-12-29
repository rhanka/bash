import { spawnSync } from "node:child_process";
import { lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve, sep } from "node:path";
import { components, pins, toolBin, toolDir, toolProblem, toolsDir, verifiedSplitBin } from "../lib.mjs";
import { readCoreSections } from "../wasm-sections.mjs";
import { auditSplit } from "./audit.mjs";
import { formatGroups } from "./graph.mjs";
import { resolveStageDir } from "./stage.mjs";

const featureNames = new Map([
  ["--enable-mutable-globals", "mutable-global"],
  ["--enable-sign-ext", "sign-extension"],
  ["--enable-bulk-memory", "bulk-memory"],
  ["--enable-nontrapping-float-to-int", "saturating-float-to-int"],
  ["--enable-reference-types", "reference-types"],
]);
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

export function splitFeatures({ args, features } = components().kernel.wasmOpt) {
  const flags = args.filter((arg) => /^(?:--(?:mvp|all|detect)-features$|--(?:enable|disable)-)/.test(arg));
  if (flags[0] !== "--mvp-features" || !flags.includes("--enable-reference-types")
    || flags.slice(1).some((flag) => !featureNames.has(flag)) || new Set(flags).size !== flags.length) {
    throw new Error(`unsupported splitter feature flags: ${flags.join(" ")}`);
  }
  const expected = new Set(["mvp", "floats", ...flags.slice(1).map((flag) => featureNames.get(flag))]);
  const validation = features.split(",");
  if (validation.length !== expected.size || validation.some((feature) => !expected.delete(feature))) {
    throw new Error(`splitter/wasm-tools feature mismatch: ${features}`);
  }
  return { flags, features };
}

function pinnedValidator(directory, required) {
  const pin = pins().find(({ name }) => name === "wasm-tools");
  if (!required && !lstatSync(toolDir(pin, directory), { throwIfNoEntry: false })) return undefined;
  const problem = toolProblem(pin, directory);
  if (problem) throw new Error(problem);
  return toolBin("wasm-tools", directory);
}

function runChecked(runner, executable, args, stage, operation) {
  const result = runner(executable, args, {
    cwd: stage, env: { ...process.env, TMPDIR: stage }, encoding: "utf8", timeout: 120_000,
  });
  if (result.error) throw new Error(`${operation}: ${result.error.message}`, { cause: result.error });
  const output = [result.stdout, result.stderr].filter(Boolean).join("\n").trim();
  if (result.status !== 0 || result.signal) {
    throw new Error(`${operation} failed (${result.signal ?? result.status}): ${output}`);
  }
  if (output) throw new Error(`${operation} emitted diagnostics: ${output}`);
}

function readOutput(file) {
  const info = lstatSync(file, { throwIfNoEntry: false });
  if (!info?.isFile() || info.nlink !== 1) throw new Error(`expected a regular staged file: ${file}`);
  return readFileSync(file);
}

function readMap(file) {
  const bytes = readOutput(file);
  try {
    return utf8.decode(bytes);
  } catch (error) {
    throw new Error(`invalid UTF-8 in splitter map: ${file}`, { cause: error });
  }
}

/** Run the verified splitter on the named control in a new child of the pilot stage. */
export function splitModules({ namedWasm, groups, allowedImports, stageDirectory, toolDirectory = toolsDir(),
  requireWasmTools = false, descriptiveExports = false, runner = spawnSync }) {
  const manifest = formatGroups(groups);
  if (!(namedWasm instanceof Uint8Array)) throw new TypeError("expected named Wasm bytes");
  const families = manifest.trimEnd().split("\n\n").map((section) => section.split("\n", 1)[0]);
  const { flags, features } = splitFeatures();
  const directory = resolve(toolDirectory);
  const executable = verifiedSplitBin(directory);
  const validator = pinnedValidator(directory, requireWasmTools);
  const parent = resolveStageDir(stageDirectory);
  mkdirSync(parent, { recursive: true });
  const stage = resolveStageDir(mkdtempSync(join(parent, "split-")));
  try {
    const input = join(stage, "named.wasm");
    const groupFile = join(stage, "groups.txt");
    const primaryFile = join(stage, "primary.wasm");
    const moduleFiles = [primaryFile, ...families.map((name) => join(stage, `${name}.wasm`))];
    const placeholderFile = `${primaryFile}.placeholders`;
    writeFileSync(input, namedWasm, { flag: "wx" });
    writeFileSync(groupFile, manifest, { flag: "wx" });
    runChecked(runner, executable, [
      input, "--multi-split", "--manifest", groupFile, "--out-prefix", stage + sep, "--output", primaryFile,
      ...(descriptiveExports ? ["-g", "--export-prefix", "lazy_"] : []),
      "--no-placeholders", "--placeholdermap", "--symbolmap", ...flags,
    ], stage, "wasm-split");
    resolveStageDir(stage);
    const expected = new Set(["named.wasm", "groups.txt", "primary.wasm.placeholders",
      ...["primary", ...families].flatMap((name) => [`${name}.wasm`, `${name}.wasm.symbols`])]);
    for (const filename of readdirSync(stage)) {
      if (!expected.delete(filename)) throw new Error(`unexpected splitter output: ${filename}`);
    }
    if (expected.size) throw new Error(`skipped splitter outputs: ${[...expected].join(", ")}`);
    const modules = moduleFiles.map((file) => {
      let bytes = readOutput(file);
      if (descriptiveExports) {
        // v132 uses -g to select descriptive interface names. Do not ship debug names.
        const { header, sections } = readCoreSections(bytes);
        bytes = Buffer.concat([header, ...sections.filter(({ customName }) => customName !== "name")
          .map(({ bytes: section }) => section)]);
        writeFileSync(file, bytes);
      }
      return { bytes, symbols: readMap(`${file}.symbols`) };
    });
    if (validator) {
      for (const file of moduleFiles) {
        runChecked(runner, validator, ["validate", "--features", features, file], stage, `wasm-tools validate ${file}`);
      }
    }
    const audit = auditSplit({
      namedWasm, groups, allowedImports, primary: modules[0],
      secondaries: families.map((name, index) => ({ name, ...modules[index + 1] })),
      placeholders: readMap(placeholderFile),
    });
    return Object.freeze({ stage, audit });
  } catch (error) {
    rmSync(stage, { recursive: true, force: true });
    throw error;
  }
}
