import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { companionCommands, getCompanionCommandNames, utilCommands } from "../packages/bash-companion/src/index.js";
import { UTIL_COMMAND_NAMES } from "../packages/bash-companion/src/utils/index.js";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const UTILS = ["cmp", "realpath", "unlink", "install"];

test("PR 4 registers cmp, realpath, unlink, install as lazy untrusted descriptors", async () => {
  assert.deepEqual(UTIL_COMMAND_NAMES, UTILS);
  assert.deepEqual(getCompanionCommandNames(), ["nice", "nohup", "ionice", "setsid", ...UTILS]);
  const cmds = utilCommands();
  assert.deepEqual(cmds.map((c) => c.name), UTILS);
  for (const cmd of cmds) {
    assert.equal(cmd.trusted, false);
    assert.equal(typeof cmd.load, "function");
    assert.equal("execute" in cmd, false);
  }
  assert.deepEqual(utilCommands({ include: ["cmp", "install"] }).map((c) => c.name), ["cmp", "install"]);
  assert.deepEqual(utilCommands({ exclude: ["unlink"] }).map((c) => c.name), ["cmp", "realpath", "install"]);
  const eager = utilCommands({ include: ["cmp"], eager: true });
  assert.equal(eager[0].trusted, false);
  assert.equal(typeof eager[0].execute, "function");
  for (const cmd of companionCommands()) assert.equal(cmd.trusted, false);
});

test("PR 4 commands execute through the lazy load path", async () => {
  const b = new Bash({ customCommands: companionCommands() });
  assert.throws(() => b.execSync("echo hi"), { name: "AsyncCapabilityError" });
  for (const name of UTILS) assert.equal((await b.exec(`${name} --version`)).exitCode, 0, name);
});

test("PR 4 leaves the core wasm artifact byte-identical", () => {
  const bytes = readFileSync(join(ROOT, "dist/js/kernel/kernel.core.wasm"));
  assert.equal(bytes.length, 2200032);
  assert.equal(createHash("sha256").update(bytes).digest("hex"),
    "19570d23ff89e582e3e2366ca27adea73cf7bc8516704f4b541051f88cc677f5");
});
