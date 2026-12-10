#!/usr/bin/env node
// Builds the spike B1 command families (kernel/families/*) for wasm32-unknown-unknown
// and copies each cdylib to tmp/spike-b1/<family>.wasm, the tree the loader reads.
// The link flags are the ones the spike measured (BRANCH.md, "Second target"): imported
// memory, so the family shares the core's linear memory, and a per-slot global base, so
// every family has its own __stack_pointer inside that memory. Node built-ins only.
// Usage: node tools/spike-b1-build.mjs [family...]
import { copyFileSync, existsSync, mkdirSync, readFileSync, renameSync, statSync } from "node:fs";
import { join } from "node:path";
import { repoRoot, tryRun } from "./lib.mjs";

/** Family names in slot order (dev, re, fs, tp: the kernel's family ids 0..3). */
export const FAMILY_NAMES = Object.freeze(["dev", "re", "fs", "tp"]);
/** Bytes per family slot inside the core's reserved family region. */
export const SLOT_SIZE = 0x2000;

/** The built core's family-region base (`k_family_region_base`, kernel/src/mem/karena.rs): the
 * 32 KiB the core reserves between its statics and its heap. Slots are read from the built core,
 * never assumed: where the region sits is a link-layout fact of this build. Throws when the core
 * is not built yet, so a stale family never links against a guessed base. */
export function coreRegionBase(root = repoRoot) {
  const corePath = join(root, "dist", "js", "kernel", "kernel.core.wasm");
  if (!existsSync(corePath)) throw new Error(`spike-b1-build: no built core at ${corePath}: run node tools/build.mjs --component kernel first`);
  const mod = new WebAssembly.Module(readFileSync(corePath));
  const stubs = {};
  for (const imp of WebAssembly.Module.imports(mod)) {
    if (imp.kind === "function") (stubs[imp.module] ??= {})[imp.name] = () => 0;
  }
  const { exports } = new WebAssembly.Instance(mod, stubs);
  const base = exports.k_family_region_base();
  if (typeof base !== "number" || base === 0) throw new Error("spike-b1-build: the built core reports no family region");
  return base;
}

/** One family's global base: its slot inside the core's family region. */
export function slotFor(family, regionBase) {
  const index = FAMILY_NAMES.indexOf(family);
  if (index < 0) throw new Error(`unknown family ${family}`);
  return regionBase + index * SLOT_SIZE;
}

/** The RUSTFLAGS of the spike: imported memory, per-slot base, 2048-byte stack, no
 * heap (imported memory stays at 18 pages to match the core), no entry point. */
export function rustflags(slot) {
  return [
    "-C link-self-contained=no",
    "-C link-arg=--import-memory=memory,memory",
    `-C link-arg=--global-base=${slot}`,
    "-C link-arg=--no-stack-first",
    "-C link-arg=--initial-heap=0",
    "-C link-arg=-z",
    "-C link-arg=stack-size=2048",
    "-C link-arg=--strip-all",
    "-C link-arg=--no-entry",
  ].join(" ");
}

/** The cargo invocation for one family; `--offline` drops out when the runner has no
 * registry cache (the families only depend on kshim, a path dependency). */
export function buildArgs(family, { offline = true } = {}) {
  return ["build", "--release", "--locked", ...(offline ? ["--offline"] : []),
    "--target", "wasm32-unknown-unknown", "--manifest-path", `kernel/families/${family}/Cargo.toml`];
}

export const builtPath = (targetDir, family) =>
  join(targetDir, "wasm32-unknown-unknown", "release", `fam_${family}.wasm`);
export const outPath = (root, family) => join(root, "tmp", "spike-b1", `${family}.wasm`);

/** Builds one family and copies its cdylib into the loader tree. Throws with the cargo
 * output when the build fails, so the caller reports a family, never a bare status. */
export function buildFamily(family, { root = repoRoot, targetDir = join(root, "tmp", "spike-b1-target"),
  offline = true, jobs = 4, env = process.env, run = tryRun, regionBase } = {}) {
  const slot = slotFor(family, regionBase ?? coreRegionBase(root));
  const r = run("cargo", buildArgs(family, { offline }), {
    cwd: root,
    env: { ...env, LC_ALL: "C", TZ: "UTC", CARGO_TARGET_DIR: targetDir,
      CARGO_BUILD_JOBS: String(jobs), RUSTFLAGS: rustflags(slot) },
  });
  if (r.status !== 0) throw new Error(`cargo build fam-${family} failed (${r.status}): ${r.stderr.trim().slice(0, 400)}`);
  const out = outPath(root, family);
  mkdirSync(join(root, "tmp", "spike-b1"), { recursive: true });
  // Written beside the destination then renamed, so the loader never reads a partial file.
  copyFileSync(builtPath(targetDir, family), `${out}.part`);
  renameSync(`${out}.part`, out);
  return { family, out, size: statSync(out).size };
}

/** Every family, in load order; a failure is reported per family and never stops the
 * others, so a partial build still yields the families that compiled. */
export function buildAll({ families = FAMILY_NAMES, ...opts } = {}) {
  return families.map((family) => {
    try {
      const r = buildFamily(family, opts);
      console.log(`spike-b1: ${family}.wasm ${r.size} bytes`);
      return { family, ok: true, ...r };
    } catch (e) {
      console.log(`spike-b1: ${family}: ${e.message}`);
      return { family, ok: false, error: e.message };
    }
  });
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const families = process.argv.slice(2).filter((a) => !a.startsWith("-"));
  const results = buildAll({ ...(families.length ? { families } : {}) });
  process.exit(results.every((r) => r.ok) ? 0 : 1);
}
