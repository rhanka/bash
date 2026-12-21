import { test } from "node:test";
import assert from "node:assert/strict";
import { Bash } from "@sentropic/bash";
import { companionCommands, utilCommands } from "../packages/bash-companion/src/index.js";

const ZSTD_CMDS = ["zstd", "unzstd", "zstdcat"];

test("zstd, unzstd, and zstdcat register as lazy untrusted descriptors", () => {
  const cmds = utilCommands({ include: ZSTD_CMDS });
  assert.deepEqual(cmds.map((c) => c.name), ZSTD_CMDS);
  for (const cmd of cmds) {
    assert.equal(cmd.trusted, false);
    assert.equal(typeof cmd.load, "function");
    assert.equal("execute" in cmd, false);
  }
  for (const cmd of utilCommands({ include: ZSTD_CMDS, eager: true })) {
    assert.equal(cmd.trusted, false);
    assert.equal(typeof cmd.execute, "function");
  }
});

test("zstd, unzstd, and zstdcat defer load until first execution", async () => {
  const loads = { zstd: 0, unzstd: 0, zstdcat: 0 };
  const spied = utilCommands({ include: ZSTD_CMDS }).map((c) => ({
    name: c.name,
    trusted: c.trusted,
    load: async () => (loads[c.name]++, c.load()),
  }));
  const b = new Bash({ customCommands: spied });
  assert.equal((await b.exec("echo idle")).stdout, "idle\n");
  assert.deepEqual(loads, { zstd: 0, unzstd: 0, zstdcat: 0 });
  assert.equal((await b.exec("zstd --version")).exitCode, 0);
  assert.deepEqual(loads, { zstd: 1, unzstd: 0, zstdcat: 0 });
  assert.equal((await b.exec("unzstd --help")).exitCode, 0);
  assert.deepEqual(loads, { zstd: 1, unzstd: 1, zstdcat: 0 });
  assert.equal((await b.exec("zstdcat -V")).exitCode, 0);
  assert.deepEqual(loads, { zstd: 1, unzstd: 1, zstdcat: 1 });
});

test("zstd commands expose help/version flags and resolve via which", async () => {
  const b = new Bash({ customCommands: companionCommands() });
  for (const name of ZSTD_CMDS) {
    assert.equal((await b.exec(`${name} --help`)).exitCode, 0, `${name} --help`);
    assert.equal((await b.exec(`${name} -h`)).exitCode, 0, `${name} -h`);
    assert.equal((await b.exec(`${name} -H`)).exitCode, 0, `${name} -H`);
    assert.equal((await b.exec(`${name} --version`)).exitCode, 0, `${name} --version`);
    assert.equal((await b.exec(`${name} -V`)).exitCode, 0, `${name} -V`);
  }
  assert.equal((await b.exec("which zstd unzstd zstdcat")).exitCode, 0);
});
