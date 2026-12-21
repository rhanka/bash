import { test } from "node:test";
import assert from "node:assert/strict";
import { Bash } from "@sentropic/bash";
import { companionCommands, utilCommands } from "../packages/bash-companion/src/index.js";

const ZSTD_CMDS = ["zstd", "unzstd", "zstdcat"];

test("zstd, unzstd, and zstdcat register as lazy untrusted descriptors", () => {
  const cmds = utilCommands({ include: ZSTD_CMDS });
  assert.deepEqual(cmds.map((c) => c.name), ZSTD_CMDS);
  for (const c of cmds) { assert.equal(c.trusted, false); assert.equal(typeof c.load, "function"); assert.equal("execute" in c, false); }
  for (const c of utilCommands({ include: ZSTD_CMDS, eager: true })) { assert.equal(c.trusted, false); assert.equal(typeof c.execute, "function"); }
});

test("zstd, unzstd, and zstdcat defer load until first execution", async () => {
  const loads = { zstd: 0, unzstd: 0, zstdcat: 0 };
  const spied = utilCommands({ include: ZSTD_CMDS }).map((c) => ({ name: c.name, trusted: c.trusted, load: async () => (loads[c.name]++, c.load()) }));
  const b = new Bash({ customCommands: spied });
  for (const [cmd, expected] of [
    ["echo idle", { zstd: 0, unzstd: 0, zstdcat: 0 }],
    ["zstd --version", { zstd: 1, unzstd: 0, zstdcat: 0 }],
    ["unzstd --help", { zstd: 1, unzstd: 1, zstdcat: 0 }],
    ["zstdcat -V", { zstd: 1, unzstd: 1, zstdcat: 1 }],
  ]) {
    const r = await b.exec(cmd);
    assert.equal(r.exitCode, 0);
    if (cmd === "echo idle") assert.equal(r.stdout, "idle\n");
    assert.deepEqual(loads, expected);
  }
});

test("zstd commands expose help/version flags and resolve via which", async () => {
  const b = new Bash({ customCommands: companionCommands() });
  for (const name of ZSTD_CMDS)
    for (const flag of ["--help", "-h", "-H", "--version", "-V"])
      assert.equal((await b.exec(`${name} ${flag}`)).exitCode, 0, `${name} ${flag}`);
  assert.equal((await b.exec("which zstd unzstd zstdcat")).exitCode, 0);
});
