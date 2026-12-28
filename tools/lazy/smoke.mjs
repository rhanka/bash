import { spawnSync } from "node:child_process";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { repoRoot, toolsDir, verifiedSplitBin } from "../lib.mjs";

const requiredFlags = [
  "--multi-split",
  "--manifest",
  "--out-prefix",
  "--placeholdermap",
  "--no-placeholders",
  "--symbolmap",
  "--output",
];

function readSplitOutput(bin, flag, root) {
  const result = spawnSync(bin, [flag], { cwd: root, encoding: "utf8", timeout: 30_000 });
  if (result.error) throw result.error;
  const output = (result.stdout ?? "") + "\n" + (result.stderr ?? "");
  if (result.status !== 0) {
    throw new Error(`wasm-split ${flag} failed (${result.signal ?? result.status}): ${output.trim()}`);
  }
  return output;
}

export function runSplitSmoke({ root = repoRoot, toolDirectory = toolsDir(root) } = {}) {
  const bin = verifiedSplitBin(resolve(toolDirectory), root);
  const version = readSplitOutput(bin, "--version", root).trim();
  if (!/\b132\b/.test(version)) throw new Error(`expected wasm-split version 132, got: ${version}`);

  const help = readSplitOutput(bin, "--help", root);
  const options = new Set(help.match(/--[\w-]+/g));
  const missing = requiredFlags.filter((flag) => !options.has(flag));
  if (missing.length) throw new Error(`wasm-split --help is missing: ${missing.join(", ")}`);
  return version;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  console.log(runSplitSmoke());
}
