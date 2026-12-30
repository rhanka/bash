import { lstatSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { dependencyOrder, validateGroups } from "./groups.mjs";

const root = fileURLToPath(new URL("../../", import.meta.url));
const scratch = resolve(root, "tmp");

export function readGroupMasks(groupsPath = new URL("./groups.json", import.meta.url)) {
  return groupMasksOf(JSON.parse(readFileSync(groupsPath, "utf8")));
}

/** Return unsigned masks, with bit positions assigned in declaration order. */
export function groupMasksOf(config) {
  const { groups } = validateGroups(config);
  if (groups.length > 32) throw new Error("module masks support at most 32 groups");
  const bits = new Map(groups.map(({ name }, index) => [name, 1 << index]));
  const groupMasks = new Map();
  const commandMasks = new Map();
  let allBits = 0;
  for (const { name, commands, dependsOn } of dependencyOrder(groups)) {
    let mask = bits.get(name);
    allBits |= mask;
    for (const dependency of dependsOn) mask |= groupMasks.get(dependency);
    groupMasks.set(name, mask >>> 0);
    for (const command of commands) commandMasks.set(command, mask >>> 0);
  }
  return { allBits: allBits >>> 0, groupMasks, commandMasks };
}

/** Convert split-audited groups and their resolver asset IDs into host installer metadata. */
export function installerManifestOf(config, audit, assetIds) {
  const { groups } = validateGroups(config);
  const { allBits, groupMasks } = groupMasksOf(config);
  const audited = new Map(audit.map((entry) => [entry.name, entry]));
  return {
    allBits,
    groups: groups.map(({ name: id, dependsOn }) => {
      const asset = audited.get(id);
      const assetId = assetIds.get(id);
      if (!asset || !Number.isSafeInteger(assetId) || assetId < 0) {
        throw new TypeError("Missing audited group or asset ID");
      }
      const { dispatchImport: table, imports, patchRanges } = asset;
      if (typeof table !== "string" || !table || !Array.isArray(imports) ||
          !imports.some((entry) => entry?.module === "primary" && entry.kind === "table" && entry.name === table)) {
        throw new TypeError(`Invalid audited dispatch import for ${id}`);
      }
      return { id, assetId, dependsOn, mask: groupMasks.get(id), imports,
        slots: patchRanges.map(({ start, count }) => ({ table, start, count })) };
    }),
  };
}

/** Build the candidate entry's trusted asset metadata from the audited split output. */
export function splitBrowserManifestOf(config, audit, { buildId, abiRevision }) {
  const { groups } = validateGroups(config);
  const dependencies = new Map([["primary", []], ...groups.map(({ name, dependsOn }) => [name, dependsOn])]);
  const assetIds = new Map(audit.map(({ name }, index) => [name, index]));
  if (audit.length !== dependencies.size || assetIds.size !== dependencies.size ||
      [...dependencies.keys()].some((name) => !assetIds.has(name))) {
    throw new TypeError("Expected audited primary and one asset per group");
  }
  const assets = Object.fromEntries(audit.map(({ name, byteLength, sha256, imports, exports }) => [name, {
    id: assetIds.get(name), byteLength, sha256, imports, exports, buildId, abiRevision,
    dependencies: dependencies.get(name).map((key) => assetIds.get(key)),
  }]));
  return { assets, installer: installerManifestOf(config, audit, assetIds) };
}

/** Resolve a staging directory inside the worktree's ignored tmp tree. */
export function resolveStageDir(directory = "tmp/lazy/pkg") {
  if (typeof directory !== "string" || directory.length === 0) throw new TypeError("staging directory must be a path");
  const target = resolve(root, directory);
  const fromScratch = relative(scratch, target);
  if (!fromScratch || fromScratch === ".." || fromScratch.startsWith(`..${sep}`) || isAbsolute(fromScratch)) {
    throw new Error(`staging directory must be under the worktree's tmp directory: ${target}`);
  }

  // Reject symlinks even if their targets do not exist yet.
  let current = root;
  for (const part of relative(root, target).split(sep)) {
    current = join(current, part);
    const entry = lstatSync(current, { throwIfNoEntry: false });
    if (!entry) break;
    if (!entry.isDirectory()) throw new Error(`invalid staging directory component: ${current}`);
  }
  return target;
}

/** The candidate browser entry and the asset directory addressed by its relative literals. */
export function splitEntryPaths(directory) {
  const stage = resolveStageDir(directory);
  return { browserEntry: join(stage, "browser-split.js"), assetsDir: join(stage, "split") };
}

/** Atomically write a JSON manifest as a single file in the staging directory. */
export function writeStageManifest(filename, manifest, directory) {
  if (typeof filename !== "string" || !filename || filename === "." || filename === ".." || /[/\\\0]/.test(filename)) {
    throw new Error("manifest filename must be a single path component");
  }
  const json = JSON.stringify(manifest, null, 2);
  if (json === undefined) throw new TypeError("manifest must be JSON serializable");
  const stage = resolveStageDir(directory);
  mkdirSync(stage, { recursive: true });
  const temporary = mkdtempSync(join(stage, ".manifest-"));
  const target = join(stage, filename);
  try {
    const file = join(temporary, "manifest");
    writeFileSync(file, `${json}\n`, { flag: "wx", mode: 0o600 });
    renameSync(file, target);
  } finally {
    rmSync(temporary, { recursive: true, force: true });
  }
  return target;
}
