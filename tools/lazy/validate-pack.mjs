import { createHash } from "node:crypto";
import { lstatSync, readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { checkRootSplitFile, checkSplitFileSet, literalPackPaths, splitPackAssets } from "./pack.mjs";

const LONG_BASE64 = /[A-Za-z0-9+/_-]{1000,}={0,2}/;
// Bare URLs need a MIME type, a data URL parameter, or the empty-media comma.
const DATA_URL = /["'`]\s*data:|\bdata:(?:application\/wasm\b|(?:[a-z0-9!#$%&*+.^_~-]+\/[a-z0-9!#$%&*+.^_~-]+)?(?:;base64,|;[a-z0-9!#$%&*+.^_~-]+=|,))/i;

function checkJavaScript(source, file) {
  if (LONG_BASE64.test(source)) throw new Error(`Shipped JavaScript embeds a long base64 literal: ${file}`);
  if (DATA_URL.test(source)) throw new Error(`Shipped JavaScript embeds a data URL: ${file}`);
}

function nonSplitIntegrity(expectedHashes, file) {
  let entry;
  if (expectedHashes instanceof Map) entry = expectedHashes.get(file);
  else if (Object.hasOwn(expectedHashes, file)) entry = expectedHashes[file];
  if (entry === undefined) throw new Error(`Missing non-split file integrity metadata: ${file}`);
  if (entry === null || typeof entry !== "object" || Array.isArray(entry) ||
      !Object.hasOwn(entry, "byteLength") || !Object.hasOwn(entry, "sha256") ||
      !Number.isSafeInteger(entry.byteLength) || entry.byteLength < 0 ||
      typeof entry.sha256 !== "string" || !/^[a-f0-9]{64}$/.test(entry.sha256)) {
    throw new Error(`Invalid non-split file integrity metadata: ${file}`);
  }
  return entry;
}

function readVerifiedFile(path, file, { byteLength, sha256 }, label) {
  const bytes = readFileSync(path);
  if (bytes.byteLength !== byteLength) throw new Error(`${label} byte length mismatch: ${file}`);
  if (createHash("sha256").update(bytes).digest("hex") !== sha256) {
    throw new Error(`${label} SHA-256 mismatch: ${file}`);
  }
  return bytes;
}

/**
 * Verify the exact package file set. With expectedHashes omitted, only split-directory files
 * are integrity-pinned by the manifest. Non-split files are allowlist-checked and subject to
 * the package content rules. A supplied expectedHashes record or Map must pin every
 * non-split expected file with its byteLength and SHA-256 digest in lowercase hex.
 */
export function validateSplitPack(pkgRoot, { splitDir, manifest, expectedFiles, expectedHashes }) {
  if (expectedHashes !== undefined && !(expectedHashes instanceof Map) &&
      (expectedHashes === null || typeof expectedHashes !== "object" || Array.isArray(expectedHashes))) {
    throw new TypeError("Expected expectedHashes to be a record or Map");
  }
  const expected = literalPackPaths(expectedFiles, "expected file");
  const declared = splitPackAssets(splitDir, manifest);
  const expectedSplit = new Set([...expected].filter((file) => file.startsWith(`${splitDir}/`)));
  checkSplitFileSet(expectedSplit, declared);
  if (!lstatSync(pkgRoot).isDirectory()) throw new Error("Package root must be a directory without symlinks");

  const checked = new Set();
  const coreDirs = new Set();
  function walk(directory) {
    for (const name of readdirSync(join(pkgRoot, directory)).sort()) {
      const file = directory ? `${directory}/${name}` : name;
      const path = join(pkgRoot, file);
      const stat = lstatSync(path);
      const inSplit = file.startsWith(`${splitDir}/`);
      if (stat.isSymbolicLink()) throw new Error(`Symlink in split package: ${file}`);
      if (stat.isDirectory() && !inSplit) {
        walk(file);
        continue;
      }
      if (inSplit && !declared.has(file)) throw new Error(`Unlisted split file: ${file}`);
      if (!inSplit) checkRootSplitFile(file);
      if (!stat.isFile()) throw new Error(`Expected a regular package file: ${file}`);
      if (!expected.has(file)) throw new Error(`Unexpected package file: ${file}`);
      checked.add(file);
      if (inSplit) {
        readVerifiedFile(path, file, declared.get(file), "Split file");
        continue;
      }
      let verifiedBytes;
      if (expectedHashes !== undefined) {
        const integrity = nonSplitIntegrity(expectedHashes, file);
        verifiedBytes = readVerifiedFile(path, file, integrity, "Non-split file");
      }
      if (file.endsWith(".wasm")) {
        if (coreDirs.has(directory)) throw new Error(`Expected one .wasm in glue directory: ${directory || "."}`);
        coreDirs.add(directory);
      } else if (file.endsWith(".js")) {
        checkJavaScript(verifiedBytes?.toString("utf8") ?? readFileSync(path, "utf8"), file);
      }
    }
  }
  walk("");
  for (const file of expected) {
    if (!checked.has(file)) throw new Error(`Missing package file: ${file}`);
  }
  return { ok: true, checkedFiles: [...checked].sort(), splitFiles: [...declared.keys()].sort() };
}
