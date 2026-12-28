#!/usr/bin/env node
// Acquires and verifies the pinned build tools. Never executes anything from an archive and never
// updates pins.json. Usage: node tools/fetch-tools.mjs [--offline] [--skip-npm] [--skip-binaryen | --with-wasm-split]
// --with-wasm-split also verifies the splitter in its own directory using the Binaryen archive.
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { repoRoot, readJson, sha256, sha256File, toolsDir, toolDir, toolProblem, tryRun, lockResolution, lockProblem, markerText, nonRegularEntries, pinsProblem, extractProblem, splitPin } from "./lib.mjs";

const args = process.argv.slice(2);
const offline = args.includes("--offline");
const skipNpm = args.includes("--skip-npm");
const withSplit = args.includes("--with-wasm-split");
if (withSplit && args.includes("--skip-binaryen")) {
  console.log("conflicting Binaryen flags");
  process.exit(1);
}
// `--skip-binaryen` drops the optimizer from the required set: a build with `--no-wasm-opt` never runs
// it, so preflight must not demand it.
const wanted = (pin) => pin.name !== "binaryen" || !args.includes("--skip-binaryen");
const pinsFile = process.env.SENTROPIC_PINS ? resolve(process.env.SENTROPIC_PINS) : join(repoRoot, "tools", "pins.json");
const dir = toolsDir();
// A non-https pin is accepted only for the test hook (SENTROPIC_PINS); the committed tools/pins.json is
// held to https by gate G8.
const testPins = Boolean(process.env.SENTROPIC_PINS);
let failed = false;

function fail(msg) {
  console.log(msg);
  failed = true;
}

async function fetchNative(pin) {
  const out = toolDir(pin, dir);
  if (toolProblem(pin, dir) === null) {
    console.log(`tool ${pin.name} ${pin.version} verified`);
    return;
  }
  if (offline) return fail(`tool ${pin.name} ${pin.version} ERROR offline and not verified: ${toolProblem(pin, dir)}`);
  if (!pin.url.startsWith("https://") && !(testPins && pin.url.startsWith("file:"))) return fail(`tool ${pin.name} ${pin.version} ERROR url is not https`);
  let buf;
  try {
    if (pin.url.startsWith("file:")) buf = readFileSync(fileURLToPath(pin.url));
    else {
      const res = await fetch(pin.url);
      if (!res.ok) return fail(`tool ${pin.name} ${pin.version} ERROR http ${res.status}`);
      buf = Buffer.from(await res.arrayBuffer());
    }
  } catch (e) {
    return fail(`tool ${pin.name} ${pin.version} ERROR download failed: ${e.message}`);
  }
  const got = sha256(buf);
  if (got !== pin.sha256) return fail(`tool ${pin.name} ${pin.version} ERROR hash mismatch: expected ${pin.sha256}, got ${got}`);
  const dl = join(dir, "dl");
  // A copy of the verified buffer is kept for inspection only, and it is not part of the verified path:
  // extraction never reads it back, so a failure to seed it does not fail the pin.
  try {
    mkdirSync(dl, { recursive: true });
    writeFileSync(join(dl, `${pin.name}-${pin.version}.tar.gz`), buf);
  } catch (e) {
    console.log(`tool ${pin.name} ${pin.version} note: archive copy not kept (${e.message})`);
  }
  rmSync(out, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  // An optional `extract` list names the archive members to keep (paths before the first component is
  // stripped); a large release then contributes only the executables the build runs.
  const members = pin.extract ?? [];
  const badList = extractProblem(pin.extract);
  if (badList) return fail(`tool ${pin.name} ${pin.version} ERROR invalid extract list: ${badList}`);
  // `-` makes tar read the archive from stdin, so the bytes unpacked are the buffer whose hash was
  // checked above; no path on disk sits between the verification and the extraction.
  const r = tryRun("tar", ["-xzf", "-", "-C", out, "--strip-components=1", "--no-same-owner", "--no-same-permissions", "--", ...members], { input: buf });
  if (r.status !== 0) return fail(`tool ${pin.name} ${pin.version} ERROR extraction failed: ${r.stderr.trim()}`);
  const odd = nonRegularEntries(out);
  if (odd.length) {
    rmSync(out, { recursive: true, force: true });
    return fail(`tool ${pin.name} ${pin.version} ERROR archive holds symbolic links or special files: ${odd.join(", ")}`);
  }
  const exe = join(out, pin.bin);
  if (!existsSync(exe)) {
    rmSync(out, { recursive: true, force: true });
    return fail(`tool ${pin.name} ${pin.version} ERROR missing executable ${pin.bin}`);
  }
  writeFileSync(join(out, ".verified"), markerText(pin, sha256File(exe)));
  const problem = toolProblem(pin, dir);
  if (problem) {
    rmSync(join(out, ".verified"), { force: true });
    return fail(`tool ${pin.name} ${pin.version} ERROR ${problem}`);
  }
  console.log(`tool ${pin.name} ${pin.version} verified`);
}

function npmInstalled(npmDir, want) {
  for (const [name, version] of Object.entries(want)) {
    try {
      if (readJson(join(npmDir, "node_modules", ...name.split("/"), "package.json")).version !== version) return false;
    } catch {
      return false;
    }
  }
  return true;
}

function fetchNpm() {
  const src = join(repoRoot, "tools");
  const npmDir = join(dir, "npm");
  const lockSrc = readJson(join(src, "package-lock.json"));
  const want = readJson(join(src, "package.json")).devDependencies;
  // The manifest, the lockfile root and the integrity of every package are checked before npm runs.
  const early = lockProblem(lockSrc, readJson(join(src, "package.json")));
  if (early) return fail(`tool npm-tools ERROR ${early}`);
  // npm versions rewrite lockfile metadata differently, so the check compares what was resolved.
  const resolved = lockResolution;
  const same = () =>
    existsSync(join(npmDir, "package-lock.json")) &&
    resolved(readJson(join(npmDir, "package-lock.json"))) === resolved(lockSrc);
  if (same() && npmInstalled(npmDir, want)) {
    console.log("tool npm-tools verified");
    return;
  }
  if (offline) return fail("tool npm-tools ERROR offline and not installed or lockfile differs");
  mkdirSync(npmDir, { recursive: true });
  copyFileSync(join(src, "package.json"), join(npmDir, "package.json"));
  copyFileSync(join(src, "package-lock.json"), join(npmDir, "package-lock.json"));
  // `npm ci` fails with TypeScript 7 (npm bug with optional platform packages), so `npm install` is used
  // with the committed lockfile; the lockfile must be unchanged afterwards.
  const r = tryRun("npm", ["install", "--ignore-scripts", "--no-audit", "--no-fund"], { cwd: npmDir });
  if (r.status !== 0) return fail(`tool npm-tools ERROR npm install failed: ${r.stderr.trim().slice(0, 500)}`);
  if (!same()) return fail("tool npm-tools ERROR lockfile changed during install");
  if (!npmInstalled(npmDir, want)) return fail("tool npm-tools ERROR installed versions differ from the manifest");
  console.log("tool npm-tools verified");
}

let pins = readJson(pinsFile).tools;
if (withSplit) {
  try {
    const split = splitPin(pins ?? []);
    pins = [...pins, split];
  } catch (e) {
    console.log(e.message);
    process.exit(1);
  }
}
if (!testPins) {
  const bad = pinsProblem(pins);
  if (bad) {
    console.log(bad);
    process.exit(1);
  }
}
for (const pin of pins) if (wanted(pin)) await fetchNative(pin);
if (!skipNpm) fetchNpm();
process.exit(failed ? 1 : 0);
