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

/** First-run args: resolve the reference tree from the registry into a lockfile. */
export function referenceLockOnlyArgs() {
  return ["install", "--package-lock-only", "--ignore-scripts", "--no-audit", "--no-fund"];
}

/** Fail closed unless the lockfile pins the exact tarball pins.json names. */
export function assertRefLockfilePin(lockText, pin) {
  let lock;
  try {
    lock = JSON.parse(lockText);
  } catch {
    throw new Error("reference lockfile is not JSON");
  }
  const entry = lock.packages?.[`node_modules/${pin.name}`];
  if (entry?.version !== pin.version) throw new Error(`reference lockfile pins ${entry?.version} != ${pin.version}`);
  if (entry?.integrity !== pin.integrity) throw new Error("reference lockfile integrity != pinned tarball integrity");
  return true;
}

/** Verifies the pinned tarball (sha512), then installs the reference WITH its
 * dependency tree from the registry: `npm ci` from the committed lockfile, or
 * first-run generation (`npm install --package-lock-only`, uploaded for the
 * owner to commit). Returns the installed package root. */
export function installReference(pin, dest, root = repoRoot, opts = {}) {
  assertCI();
  rmSync(dest, { recursive: true, force: true });
  mkdirSync(dest, { recursive: true });
  mkdirSync(join(root, "tmp", "bench-tmp"), { recursive: true });
  const buf = Buffer.from(fetchSync(pin.tarball));
  if (!verifyIntegrity(buf, pin.integrity)) throw new Error(`reference tarball integrity mismatch for ${pin.name}@${pin.version}`);
  const consumer = join(dest, "consumer");
  mkdirSync(consumer, { recursive: true });
  writeFileSync(join(consumer, "package.json"), readFileSync(join(refConsumerDir(root), "package.json")));
  const templateLock = join(refConsumerDir(root), "package-lock.json");
  if (existsSync(templateLock)) {
    const lock = readFileSync(templateLock, "utf8");
    assertRefLockfilePin(lock, pin);
    writeFileSync(join(consumer, "package-lock.json"), lock);
  } else {
    execFileSync("npm", referenceLockOnlyArgs(), { cwd: consumer, env: npmEnv(root, false), stdio: "pipe" });
    const generated = readFileSync(join(consumer, "package-lock.json"), "utf8");
    assertRefLockfilePin(generated, pin);
    const outDir = opts.resultsDir ?? join(root, "tmp", "bench-results");
    mkdirSync(outDir, { recursive: true });
    writeFileSync(join(outDir, "ref-consumer-package-lock.json"), generated);
  }
  execFileSync("npm", referenceInstallArgs(), { cwd: consumer, env: npmEnv(root, false), stdio: "pipe" });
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

/** Static `import`/`export ... from` specifiers of one file, paths only. Clean
 * room: only the specifier strings are read; nothing else of the contents. */
function staticImportSpecifiers(text) {
  const specs = new Set();
  for (const re of [/import\s+(?:[^'"]*?\sfrom\s+)?['"]([^'"]+)['"]/g, /export\s+[^'"]*?\sfrom\s+['"]([^'"]+)['"]/g]) {
    let m;
    while ((m = re.exec(text)) !== null) specs.add(m[1]);
  }
  return specs;
}

/** Resolves a relative specifier to a shipped file, or null when it cannot be
 * resolved from file paths alone (bare, absolute and URL imports excluded). */
function resolveRelativeImport(spec, fromDir, refRoot) {
  if (!spec.startsWith(".")) return null;
  const base = join(refRoot, fromDir, spec);
  const candidates = [base, `${base}.js`, `${base}.mjs`, `${base}.cjs`, join(base, "index.js")];
  return candidates.find((c) => existsSync(c)) ?? null;
}

/** Browser-entry sizes, separate from the whole-package total: the package's
 * `browser` entry plus its static-import closure, resolved from package
 * metadata and file paths only. Falls back to the entry file alone when the
 * closure cannot be resolved. Clean room: file sizes and metadata only; file
 * contents are never inspected beyond the import specifiers above. */
export function referenceBrowserSizes(refRoot) {
  const pkg = JSON.parse(readFileSync(join(refRoot, "package.json"), "utf8"));
  const entry = resolveBrowserEntry(pkg);
  if (!entry || !existsSync(join(refRoot, entry))) return { entry, files: [], raw: 0, gzip: 0 };
  const seen = new Set(), queue = [join(refRoot, entry)], perFile = {};
  let raw = 0, gzip = 0;
  while (queue.length) {
    const full = queue.pop();
    if (seen.has(full)) continue;
    seen.add(full);
    const bytes = readFileSync(full);
    const gz = gzipSync(bytes, { level: 9 }).length;
    perFile[full] = { raw: bytes.length, gzip: gz };
    raw += bytes.length;
    gzip += gz;
    const dir = full.slice(0, full.lastIndexOf("/"));
    for (const spec of staticImportSpecifiers(bytes.toString("utf8"))) {
      const hit = resolveRelativeImport(spec, dir.slice(refRoot.length + 1), refRoot);
      if (hit && !seen.has(hit)) queue.push(hit);
    }
  }
  const files = [...seen].map((f) => f.slice(refRoot.length + 1)).sort();
  return { entry, files, raw, gzip, perFile };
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
