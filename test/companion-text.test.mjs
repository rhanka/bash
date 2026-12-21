import { test } from "node:test";
import assert from "node:assert/strict";
import { Bash } from "@sentropic/bash";
import { companionCommands, utilCommands } from "../packages/bash-companion/src/index.js";

const TEXT_UTILS = ["sha512sum", "bc"];

test("sha512sum and bc register as lazy untrusted descriptors", () => {
  const cmds = utilCommands({ include: TEXT_UTILS });
  assert.deepEqual(cmds.map((c) => c.name), TEXT_UTILS);
  for (const cmd of cmds) {
    assert.equal(cmd.trusted, false);
    assert.equal(typeof cmd.load, "function");
    assert.equal("execute" in cmd, false);
  }
  const eager = utilCommands({ include: TEXT_UTILS, eager: true });
  for (const cmd of eager) {
    assert.equal(cmd.trusted, false);
    assert.equal(typeof cmd.execute, "function");
  }
});

test("sha512sum and bc defer load until first execution", async () => {
  const cmds = utilCommands({ include: TEXT_UTILS });
  const loads = { sha512sum: 0, bc: 0 };
  const spied = cmds.map((c) => ({
    name: c.name,
    trusted: c.trusted,
    load: async () => {
      loads[c.name]++;
      return c.load();
    },
  }));
  const b = new Bash({ customCommands: spied });
  assert.equal((await b.exec("echo idle")).stdout, "idle\n");
  assert.deepEqual(loads, { sha512sum: 0, bc: 0 });
  assert.equal((await b.exec("printf abc | sha512sum")).exitCode, 0);
  assert.deepEqual(loads, { sha512sum: 1, bc: 0 });
  assert.equal((await b.exec("printf '2+2\\n' | bc")).stdout, "4\n");
  assert.deepEqual(loads, { sha512sum: 1, bc: 1 });
});

test("sha512sum and bc expose --help/--version and work via companionCommands", async () => {
  const b = new Bash({ customCommands: companionCommands() });
  for (const name of TEXT_UTILS) {
    assert.equal((await b.exec(`${name} --help`)).exitCode, 0, `${name} --help`);
    assert.equal((await b.exec(`${name} --version`)).exitCode, 0, `${name} --version`);
  }
  assert.equal((await b.exec("which sha512sum bc")).exitCode, 0);
});
