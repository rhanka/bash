import { test } from "node:test";
import assert from "node:assert/strict";
import { Bash } from "@sentropic/bash";
import { companionCommands, utilCommands } from "../packages/bash-companion/src/index.js";

test("patch registers as a lazy untrusted descriptor", () => {
  const [lazy] = utilCommands({ include: ["patch"] });
  assert.equal(lazy.name, "patch");
  assert.equal(lazy.trusted, false);
  assert.equal(typeof lazy.load, "function");
  assert.equal("execute" in lazy, false);
  const [eager] = utilCommands({ include: ["patch"], eager: true });
  assert.equal(eager.trusted, false);
  assert.equal(typeof eager.execute, "function");
});

test("patch defers load until first execution", async () => {
  const [cmd] = utilCommands({ include: ["patch"] });
  let loads = 0;
  const b = new Bash({
    customCommands: [{ name: cmd.name, trusted: cmd.trusted, load: async () => (loads++, cmd.load()) }],
  });
  assert.equal((await b.exec("echo idle")).stdout, "idle\n");
  assert.equal(loads, 0);
  assert.equal((await b.exec("patch --version")).exitCode, 0);
  assert.equal(loads, 1);
});

test("patch exposes --help/--version and discovers via which", async () => {
  const b = new Bash({ customCommands: companionCommands() });
  const h = await b.exec("patch --help");
  assert.equal(h.exitCode, 0);
  assert.match(h.stdout, /Usage: patch/);
  const v = await b.exec("patch --version");
  assert.equal(v.exitCode, 0);
  assert.match(v.stdout, /^GNU patch 2\.8/);
  assert.equal((await b.exec("which patch")).exitCode, 0);
});
