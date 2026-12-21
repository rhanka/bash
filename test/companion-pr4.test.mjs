import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { companionCommands, getCompanionCommandNames, utilCommands } from "../packages/bash-companion/src/index.js";
import { UTIL_COMMAND_NAMES } from "../packages/bash-companion/src/utils/index.js";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const SRC_DIR = join(ROOT, "packages/bash-companion/src");
const UTILS = ["cmp", "realpath", "unlink", "install", "dd", "xxd", "shuf", "sha512sum", "bc", "zstd", "unzstd", "zstdcat", "unzip", "patch"];

function listJsFiles(dir) {
  const files = [];
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) files.push(...listJsFiles(full));
    else if (entry.endsWith(".js")) files.push(full);
  }
  return files;
}

test("PR 4 registers cmp, realpath, unlink, install as lazy untrusted descriptors", async () => {
  assert.deepEqual(UTIL_COMMAND_NAMES, UTILS);
  assert.deepEqual(getCompanionCommandNames(), [
    "nice", "nohup", "ionice", "setsid",
    ...UTILS,
    "pgrep", "ps", "df", "uptime", "id", "nproc", "pkill", "free",
  ]);
  const cmds = utilCommands();
  assert.deepEqual(cmds.map((c) => c.name), UTILS);
  for (const cmd of cmds) {
    assert.equal(cmd.trusted, false);
    assert.equal(typeof cmd.load, "function");
    assert.equal("execute" in cmd, false);
  }
  assert.deepEqual(utilCommands({ include: ["cmp", "install"] }).map((c) => c.name), ["cmp", "install"]);
  assert.deepEqual(utilCommands({ exclude: ["unlink"] }).map((c) => c.name), ["cmp", "realpath", "install", "dd", "xxd", "shuf", "sha512sum", "bc", "zstd", "unzstd", "zstdcat", "unzip", "patch"]);
  const eager = utilCommands({ include: ["cmp"], eager: true });
  assert.equal(eager[0].trusted, false);
  assert.equal(typeof eager[0].execute, "function");
  for (const cmd of companionCommands()) assert.equal(cmd.trusted, false);
});

test("PR 4 commands execute through the lazy load path", async () => {
  const b = new Bash({ customCommands: companionCommands() });
  assert.throws(() => b.execSync("echo hi"), { name: "AsyncCapabilityError" });
  for (const name of UTILS) {
    const flag = name === "xxd" ? "-v" : "--version";
    assert.equal((await b.exec(`${name} ${flag}`)).exitCode, 0, name);
  }
});

test("PR 4 adds no kernel import and no size-budget entry", () => {
  for (const file of listJsFiles(SRC_DIR)) {
    const src = readFileSync(file, "utf8");
    // The companion must not depend on the kernel bytes: no import specifier may
    // reach kernel/ or dist/js/kernel, and no file may reference the size budget.
    assert.doesNotMatch(src, /from\s+["'][^"']*(kernel|dist\/js)[^"']*["']/, file);
    assert.doesNotMatch(src, /import\(\s*["'][^"']*(kernel|dist\/js)[^"']*["']\s*\)/, file);
    assert.doesNotMatch(src, /require\(\s*["'][^"']*(kernel|dist\/js)[^"']*["']\s*\)/, file);
    assert.doesNotMatch(src, /size-budget/, file);
  }
  const budget = readFileSync(join(ROOT, "size-budget.json"), "utf8");
  assert.doesNotMatch(budget, /bash-companion/);
});

test("PR 4 built package loads and runs a trivial script with the utils registered", async () => {
  const b = new Bash({ customCommands: utilCommands() });
  const r = await b.exec("echo hello");
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, "hello\n");
  assert.equal(r.stderr, "");
  const c = await b.exec("cmp --version");
  assert.equal(c.exitCode, 0);
});
