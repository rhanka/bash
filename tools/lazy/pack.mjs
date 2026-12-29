import { writeStageManifest } from "./stage.mjs";

export const ROOT_MONOLITH = "dist/js/kernel/kernel.core.wasm";
const JCO_COMPONENT = "dist/kernel.component.wasm";

export function literalPackPaths(paths, label) {
  if (!Array.isArray(paths)) throw new TypeError(`Expected a list of ${label}`);
  const seen = new Set();
  for (const path of paths) {
    if (typeof path !== "string" || !path.split("/").every((part) =>
      /^[A-Za-z0-9_.@-]+$/.test(part) && part !== "." && part !== "..")) {
      throw new Error(`Expected a literal package path in ${label}: ${String(path)}`);
    }
    if (seen.has(path)) throw new Error(`Duplicate ${label} path: ${path}`);
    seen.add(path);
  }
  return seen;
}

export function splitPackAssets(splitDir, manifest) {
  literalPackPaths([splitDir], "split directory");
  const assets = manifest?.assets;
  if (!assets || !Object.hasOwn(assets, "primary")) throw new Error("Missing primary split asset");
  const paths = new Map();
  const ids = new Set();
  for (const [name, entry] of Object.entries(assets)) {
    if ((name !== "primary" && !/^m-[a-z0-9]+(?:-[a-z0-9]+)*$/.test(name)) ||
        entry?.file !== `${name}.wasm`) {
      throw new Error(`Expected a literal split asset filename for ${name}`);
    }
    if (!Number.isSafeInteger(entry.id) || entry.id < 0 || ids.has(entry.id)) {
      throw new Error(`Invalid or duplicate split asset ID: ${entry.file}`);
    }
    if (!Number.isSafeInteger(entry.byteLength) || entry.byteLength <= 0 ||
        typeof entry.sha256 !== "string" || !/^[a-f0-9]{64}$/.test(entry.sha256)) {
      throw new Error(`Invalid split asset integrity metadata: ${entry.file}`);
    }
    ids.add(entry.id);
    paths.set(`${splitDir}/${entry.file}`, entry);
  }
  return paths;
}

export function checkSplitFileSet(files, declared) {
  for (const file of declared.keys()) {
    if (!files.has(file)) throw new Error(`Missing split file: ${file}`);
  }
  for (const file of files) {
    if (!declared.has(file)) throw new Error(`Unlisted split file or wrong split directory: ${file}`);
  }
}

export function checkRootSplitFile(file) {
  if (file === ROOT_MONOLITH) throw new Error(`Root monolith alongside split assets: ${file}`);
  if (file === JCO_COMPONENT || file.startsWith("dist/js/jco/")) {
    throw new Error(`JCO file in root split package: ${file}`);
  }
  if (file.endsWith("/primary.wasm") || file === "primary.wasm") {
    throw new Error(`Duplicate primary outside the split directory: ${file}`);
  }
}

/** Replace the default root core with explicit package-relative split paths. */
export function buildSplitPackPlan({ files, splitFiles, splitDir, manifest }) {
  const root = literalPackPaths(files, "root file");
  const split = literalPackPaths(splitFiles, "split file");
  const declared = splitPackAssets(splitDir, manifest);
  checkSplitFileSet(split, declared);
  if (!root.delete(ROOT_MONOLITH)) throw new Error(`Missing root monolith: ${ROOT_MONOLITH}`);
  for (const file of root) {
    checkRootSplitFile(file);
    if (file.endsWith(".wasm") || file === splitDir ||
        file.startsWith(`${splitDir}/`) || splitDir.startsWith(`${file}/`)) {
      throw new Error(`Unexpected file in the root allowlist: ${file}`);
    }
  }
  return { files: [...root, ...split].sort(), splitDir, splitFiles: [...split].sort() };
}

/** Stage metadata under the worktree's ignored tmp tree using the stage directory gate. */
export function stageSplitPack(options, directory) {
  const plan = buildSplitPackPlan(options);
  return writeStageManifest("split-pack.json", { ...plan, manifest: options.manifest }, directory);
}
