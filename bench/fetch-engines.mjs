// Pinned reference fetching (SZ §8.1). CI only. Clean room: package.json is
// metadata; file bytes are measured (raw + gzip sizes) but never inspected.
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { join } from "node:path";
import { repoRoot } from "../tools/lib.mjs";

/** The bench refuses to run outside a GitHub-hosted runner (SZ §8.1). */
export function assertCI(env = process.env) {
  if (env.GITHUB_ACTIONS !== "true" || !(env.GITHUB_RUN_ID ?? env.RUNNER_OS)) {
    throw new Error("bench: refuses to run outside CI (owner rule SZ 8.1; GitHub-hosted runner only)");
  }
}

/** True for a buffer whose digest matches a "sha512-<base64>" (or sha384/sha256) integrity. */
export function verifyIntegrity(buf, integrity) {
  const m = /^(sha512|sha384|sha256)-([A-Za-z0-9+/]+={0,2})$/.exec(integrity ?? "");
  if (!m) return false;
  return createHash(m[1]).update(buf).digest("base64") === m[2];
}

/** Node entry from package metadata only: exports "." default, then main/module/browser. */
export function resolveNodeEntry(pkg) {
  const dot = typeof pkg.exports?.["."] === "string" ? pkg.exports["."] : pkg.exports?.["."]?.default;
  return dot ?? pkg.main ?? pkg.module ?? pkg.browser ?? null;
}

/** Engines live under the worktree tmp, never /tmp. */
export function enginesDir(root = repoRoot) {
  return join(root, "tmp", "bench-engines");
}

function npmEnv(root, offline = true) {
  const env = {
    ...process.env, LC_ALL: "C", TZ: "UTC", TMPDIR: join(root, "tmp", "bench-tmp"),
    npm_config_cache: join(root, "tmp", "npmcache"),
  };
  if (offline) env.npm_config_offline = "true"; // ours stays offline: zero runtime deps
  return env;
}

/** Committed reference-consumer template (a base judge path, bench/**). */
export function refConsumerDir(root = repoRoot) {
  return join(root, "bench", "ref-consumer");
}

/** True once the owner has committed the first-run package-lock.json. */
export function hasRefLockfile(root = repoRoot) {
  return existsSync(join(refConsumerDir(root), "package-lock.json"));
}

/** npm ci args for the reference: online (CI has network), reproducible, no scripts. */
export function referenceInstallArgs() {
  return ["ci", "--ignore-scripts", "--no-audit", "--no-fund"];
}

/** Legacy first-run lockfile generation args. No longer used: a missing
 * lockfile fails closed (no live install). Kept for diagnostics only. */
export function referenceLockOnlyArgs() {
  return ["install", "--package-lock-only", "--ignore-scripts", "--no-audit", "--no-fund"];
}

const REGISTRY_RE = /^https:\/\/registry\.npmjs\.org\//;

/** Fail closed unless the lockfile pins the exact tarball pins.json names AND
 * every package resolves over the npm registry with a sha512 integrity. The
 * reference entry must resolve to the pinned tarball URL itself. Requires
 * lockfileVersion 2 or 3 (v1 installs from lock.dependencies, which this
 * function does not audit). */
export function assertRefLockfilePin(lockText, pin) {
  let lock;
  try {
    lock = JSON.parse(lockText);
  } catch {
    throw new Error("reference lockfile is not JSON");
  }
  if (lock.lockfileVersion !== 2 && lock.lockfileVersion !== 3) {
    throw new Error(`reference lockfileVersion ${lock.lockfileVersion ?? "missing"} != 2 or 3`);
  }
  const entry = lock.packages?.[`node_modules/${pin.name}`];
  if (entry?.version !== pin.version) throw new Error(`reference lockfile pins ${entry?.version} != ${pin.version}`);
  if (entry?.integrity !== pin.integrity) throw new Error("reference lockfile integrity != pinned tarball integrity");
  if (entry?.resolved !== pin.tarball) throw new Error(`reference lockfile resolved != pinned tarball (${entry?.resolved ?? "missing"})`);
  for (const [key, p] of Object.entries(lock.packages ?? {})) {
    if (key === "") continue;
    if (!p || typeof p.version !== "string") throw new Error(`reference lockfile package ${key} has no version`);
    if (!/^sha512-[A-Za-z0-9+/]+={0,2}$/.test(p.integrity ?? "")) throw new Error(`reference lockfile package ${key} has no sha512 integrity`);
    if (!REGISTRY_RE.test(p.resolved ?? "")) throw new Error(`reference lockfile package ${key} is not resolved from the registry: ${p.resolved ?? "missing"}`);
  }
  return true;
}

/** Checks the committed lockfile pins every package against the registry,
 * then installs via `npm ci` (the single download; npm verifies the tarball
 * sha512 against the lockfile, which assertRefLockfilePin already pinned to
 * pins.json, so no separate pre-fetch download is needed). A missing
 * lockfile fails closed; there is no live fallback install. Returns the
 * installed package root. */
export function installReference(pin, dest, root = repoRoot, opts = {}) {
  assertCI();
  rmSync(dest, { recursive: true, force: true });
  mkdirSync(dest, { recursive: true });
  mkdirSync(join(root, "tmp", "bench-tmp"), { recursive: true });
  const consumer = join(dest, "consumer");
  mkdirSync(consumer, { recursive: true });
  writeFileSync(join(consumer, "package.json"), readFileSync(join(refConsumerDir(root), "package.json")));
  const templateLock = join(refConsumerDir(root), "package-lock.json");
  if (!existsSync(templateLock)) {
    throw new Error("reference lockfile missing (bench/ref-consumer/package-lock.json); refusing live unpinned install (SZ §8.1)");
  }
  const lock = readFileSync(templateLock, "utf8");
  assertRefLockfilePin(lock, pin);
  writeFileSync(join(consumer, "package-lock.json"), lock);
  execFileSync("npm", referenceInstallArgs(), { cwd: consumer, env: npmEnv(root, false), stdio: "pipe" });
  // npm ci verifies the tarball integrity against the lockfile pin (which
  // already equals pins.json), so the install is verified without a second
  // download.
  return join(consumer, "node_modules", pin.name);
}

/** Packs our tree and installs it offline next to the reference. */
export function installOurs(source, dest, root = repoRoot) {
  assertCI();
  rmSync(dest, { recursive: true, force: true });
  mkdirSync(dest, { recursive: true });
  const out = execFileSync("npm", ["pack", "--offline", "--json", "--ignore-scripts", "--pack-destination", dest],
    { cwd: source, env: npmEnv(root), encoding: "utf8" });
  const tarball = join(dest, JSON.parse(out)[0].filename);
  const consumer = join(dest, "consumer");
  mkdirSync(consumer, { recursive: true });
  writeFileSync(join(consumer, "package.json"), JSON.stringify({ name: "bench-consumer", version: "0.0.0", private: true, type: "module" }));
  execFileSync("npm", ["install", "--offline", "--ignore-scripts", "--no-audit", "--no-fund", tarball],
    { cwd: consumer, env: npmEnv(root), stdio: "pipe" });
  return join(consumer, "node_modules", JSON.parse(readFileSync(join(source, "package.json"), "utf8")).name);
}

/** Browser entry from package metadata only: the `./browser` subpath export, then
 * the `browser` field, then a `browser` condition on `.`, else the node entry. */
export function resolveBrowserEntry(pkg) {
  const named = pkg.exports?.["./browser"];
  if (typeof named === "string") return named;
  if (named && typeof named === "object") return named.browser ?? named.default ?? null;
  if (typeof pkg.browser === "string") return pkg.browser;
  const dot = pkg.exports?.["."];
  if (dot && typeof dot === "object") return dot.browser ?? dot.default ?? null;
  if (typeof dot === "string") return dot;
  return pkg.main ?? pkg.module ?? null;
}

/** Browser entry name from package.json metadata only (clean room): the
 * `./browser` export, `browser` field, `.` browser condition, else node entry.
 * No just-bash file content is decoded or parsed; only package.json metadata
 * plus, by the caller, whole-package raw/gzip byte totals are used. The
 * injectable reader exists so tests can prove only package.json is read. */
export function referenceBrowserSizes(refRoot, readImpl = (p) => readFileSync(p, "utf8")) {
  const text = readImpl(join(refRoot, "package.json"));
  const pkg = JSON.parse(typeof text === "string" ? text : String(text));
  return { entry: resolveBrowserEntry(pkg) };
}

/** Sizes only, black box: shipped file list from pack metadata, raw + gzip bytes. */
export function referenceFileSizes(refRoot) {
  const out = execFileSync("npm", ["pack", "--offline", "--dry-run", "--json", "--ignore-scripts"],
    { cwd: refRoot, env: { ...process.env, npm_config_offline: "true" }, encoding: "utf8" });
  const files = JSON.parse(out)[0].files.map(({ path }) => path).sort();
  const perFile = {};
  let raw = 0, gzip = 0;
  for (const path of files) {
    const full = join(refRoot, path);
    if (!existsSync(full)) continue;
    const bytes = readFileSync(full);
    const gz = gzipSync(bytes, { level: 9 }).length;
    perFile[path] = { raw: bytes.length, gzip: gz };
    raw += bytes.length;
    gzip += gz;
  }
  const pkg = JSON.parse(readFileSync(join(refRoot, "package.json"), "utf8"));
  return { files, perFile, raw, gzip, entry: resolveNodeEntry(pkg) };
}
