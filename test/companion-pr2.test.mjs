import { test } from "node:test";
import assert from "node:assert/strict";
import { Bash } from "@sentropic/bash";
import { companionCommands, getCompanionCommandNames, sysCommands } from "../packages/bash-companion/src/index.js";
import { SYS_COMMAND_NAMES } from "../packages/bash-companion/src/sys.js";

const SYS = ["pgrep", "ps", "df", "uptime", "id", "nproc", "pkill", "free"];

test("PR 2 registers all 8 virtual system commands as lazy untrusted descriptors", () => {
  assert.deepEqual(SYS_COMMAND_NAMES, SYS);
  assert.deepEqual(getCompanionCommandNames(), [
    "nice", "nohup", "ionice", "setsid",
    "cmp", "realpath", "unlink", "install", "dd", "xxd", "shuf", "sha512sum", "bc", "zstd", "unzstd", "zstdcat", "unzip", "patch",
    ...SYS,
  ]);
  const cmds = sysCommands();
  assert.deepEqual(cmds.map((c) => c.name), SYS);
  for (const cmd of cmds) {
    assert.equal(cmd.trusted, false);
    assert.equal(typeof cmd.load, "function");
    assert.equal("execute" in cmd, false);
  }
  assert.deepEqual(sysCommands({ include: ["ps", "id"] }).map((c) => c.name), ["ps", "id"]);
  assert.deepEqual(sysCommands({ exclude: ["pkill"] }).map((c) => c.name), SYS.filter((n) => n !== "pkill"));
  const eager = sysCommands({ include: ["id"], eager: true });
  assert.equal(eager[0].trusted, false);
  assert.equal(typeof eager[0].execute, "function");
  for (const cmd of companionCommands()) assert.equal(cmd.trusted, false);
});

test("PR 2 lazy load is deferred until first execution and disables execSync", async () => {
  const [ps] = sysCommands({ include: ["ps"] });
  let loads = 0;
  const b = new Bash({
    customCommands: [{
      name: ps.name,
      trusted: ps.trusted,
      load: async () => {
        loads++;
        return ps.load();
      },
    }],
  });
  assert.throws(() => b.execSync("echo hi"), { name: "AsyncCapabilityError" });
  assert.equal((await b.exec("echo untouched")).stdout, "untouched\n");
  assert.equal(loads, 0);
  const r = await b.exec("ps");
  assert.equal(r.exitCode, 0);
  assert.match(r.stdout, /bash/);
  assert.equal(loads, 1);
});

test("PR 2 commands execute cleanly through companionCommands and expose --version/--help", async () => {
  const b = new Bash({ customCommands: companionCommands() });
  for (const name of SYS) {
    const v = await b.exec(`${name} --version`);
    assert.equal(v.exitCode, 0, `${name} --version`);
    assert.match(v.stdout, new RegExp(`^${name} `), name);
    const h = await b.exec(`${name} --help`);
    assert.equal(h.exitCode, 0, `${name} --help`);
  }
  assert.equal((await b.exec("which pgrep ps df uptime id nproc pkill free")).exitCode, 0);
});
