import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash } from "@sentropic/bash";
import { companionCommands, utilCommands } from "../packages/bash-companion/src/index.js";

test("unzip registers as a lazy untrusted descriptor", () => {
  const cmds = utilCommands({ include: ["unzip"] });
  assert.deepEqual(cmds.map((c) => c.name), ["unzip"]);
  assert.equal(cmds[0].trusted, false);
  assert.equal(typeof cmds[0].load, "function");
  assert.equal("execute" in cmds[0], false);
  const eager = utilCommands({ include: ["unzip"], eager: true });
  assert.equal(eager[0].trusted, false);
  assert.equal(typeof eager[0].execute, "function");
});

test("unzip defers load until first execution", async () => {
  const [cmd] = utilCommands({ include: ["unzip"] });
  let loads = 0;
  const spied = [{ name: cmd.name, trusted: cmd.trusted, load: async () => (loads++, cmd.load()) }];
  const b = new Bash({ customCommands: spied });
  assert.equal((await b.exec("echo idle")).stdout, "idle\n");
  assert.equal(loads, 0);
  assert.equal((await b.exec("unzip --help")).exitCode, 0);
  assert.equal(loads, 1);
});

test("unzip exposes --help/--version and is discoverable via companionCommands", async () => {
  const b = new Bash({ customCommands: companionCommands() });
  assert.equal((await b.exec("unzip --help")).exitCode, 0);
  assert.equal((await b.exec("unzip --version")).exitCode, 0);
  assert.equal((await b.exec("which unzip")).exitCode, 0);
});

test("unzip source modules contain no node:* imports", () => {
  for (const f of ["inflate.js", "unzip-zip.js", "unzip-fs.js", "unzip.js"]) {
    const src = readFileSync(new URL(`../packages/bash-companion/src/utils/${f}`, import.meta.url), "utf8");
    assert.doesNotMatch(src, /from\s+["']node:/);
    assert.doesNotMatch(src, /import\s*\(\s*["']node:/);
  }
});
