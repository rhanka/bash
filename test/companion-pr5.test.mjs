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

test("PR 5 registers dd, xxd, shuf as lazy untrusted descriptors", () => {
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
  assert.deepEqual(utilCommands({ include: ["dd", "shuf"] }).map((c) => c.name), ["dd", "shuf"]);
  assert.deepEqual(utilCommands({ exclude: ["xxd"] }).map((c) => c.name), ["cmp", "realpath", "unlink", "install", "dd", "shuf", "sha512sum", "bc", "zstd", "unzstd", "zstdcat", "unzip", "patch"]);
  const eager = utilCommands({ include: ["dd"], eager: true });
  assert.equal(eager[0].trusted, false);
  assert.equal(typeof eager[0].execute, "function");
  for (const cmd of companionCommands()) assert.equal(cmd.trusted, false);
});

test("PR 5 defers lazy load until first execution", async () => {
  const b = new Bash({ customCommands: companionCommands() });
  assert.throws(() => b.execSync("echo hi"), { name: "AsyncCapabilityError" });
  for (const [name, flag] of [["dd", "--version"], ["xxd", "-v"], ["shuf", "--version"]]) {
    assert.equal((await b.exec(`${name} ${flag}`)).exitCode, 0, name);
  }
  const [dd] = companionCommands({ include: ["dd"] });
  let loads = 0;
  const b2 = new Bash();
  b2.registerCommand({ name: dd.name, trusted: dd.trusted, load: async () => (loads++, dd.load()) });
  assert.equal((await b2.exec("echo untouched")).stdout, "untouched\n");
  assert.equal(loads, 0);
  assert.equal((await b2.exec("dd --version")).exitCode, 0);
  assert.equal(loads, 1);
});

test("PR 5 adds no node:*, kernel import, or size-budget entry", () => {
  for (const file of listJsFiles(SRC_DIR)) {
    const src = readFileSync(file, "utf8");
    assert.doesNotMatch(src, /from\s+["'][^"']*(kernel|dist\/js)[^"']*["']/, file);
    assert.doesNotMatch(src, /import\(\s*["'][^"']*(kernel|dist\/js)[^"']*["']\s*\)/, file);
    assert.doesNotMatch(src, /require\(\s*["'][^"']*(kernel|dist\/js)[^"']*["']\s*\)/, file);
    assert.doesNotMatch(src, /size-budget/, file);
    assert.doesNotMatch(src, /from\s+["']node:|import\(["']node:|require\(["']node:/, file);
  }
  assert.doesNotMatch(readFileSync(join(ROOT, "size-budget.json"), "utf8"), /bash-companion/);
});

test("PR 5 runs dd, xxd, and shuf end to end", async () => {
  const b = new Bash({ customCommands: utilCommands() });
  const d = await b.exec("dd conv=ucase status=none", { stdin: "abc" });
  assert.deepEqual([d.exitCode, d.stdout], [0, "ABC"]);
  const x = await b.exec("printf 'hi' | xxd | xxd -r");
  assert.deepEqual([x.exitCode, x.stdout], [0, "hi"]);
  const s1 = await b.exec("shuf -e a b c");
  const s2 = await b.exec("shuf -e a b c");
  assert.equal(s1.stdout, s2.stdout);
  assert.deepEqual(s1.stdout.trim().split("\n").sort(), ["a", "b", "c"]);
});
