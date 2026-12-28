import { lstatSync, mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../", import.meta.url));
const scratch = resolve(root, "tmp");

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
