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

function npmEnv(root) {
  return {
    ...process.env, LC_ALL: "C", TZ: "UTC", TMPDIR: join(root, "tmp", "bench-tmp"),
    npm_config_cache: join(root, "tmp", "npmcache"), npm_config_offline: "true",
  };
}

/** Downloads the pinned tarball, verifies its integrity, and installs it offline
 * into a fresh consumer. Returns the installed package root. */
export function installReference(pin, dest, root = repoRoot) {
  assertCI();
  rmSync(dest, { recursive: true, force: true });
  mkdirSync(dest, { recursive: true });
  mkdirSync(join(root, "tmp", "bench-tmp"), { recursive: true });
  const res = fetchSync(pin.tarball);
  const buf = Buffer.from(res);
  if (!verifyIntegrity(buf, pin.integrity)) throw new Error(`reference tarball integrity mismatch for ${pin.name}@${pin.version}`);
  const tarball = join(dest, `${pin.name}-${pin.version}.tgz`);
  writeFileSync(tarball, buf);
  const consumer = join(dest, "consumer");
  mkdirSync(consumer, { recursive: true });
  writeFileSync(join(consumer, "package.json"), JSON.stringify({ name: "bench-consumer", version: "0.0.0", private: true, type: "module" }));
  execFileSync("npm", ["install", "--offline", "--ignore-scripts", "--no-audit", "--no-fund", tarball],
    { cwd: consumer, env: npmEnv(root), stdio: "pipe" });
  return join(consumer, "node_modules", pin.name);
}

function fetchSync(url) {
  // One curl process: no dependency, no partial reads.
  return execFileSync("curl", ["--fail", "--silent", "--show-error", "--location", "--max-time", "120", url], { maxBuffer: 256 << 20 });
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
