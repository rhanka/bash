import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, MountableFs } from "../host/index.js";

const names = ["alias", "false", "help", "history", "true", "unalias"];
const dirs = ["/bin", "/usr/bin"];
const statuses = [["false", 1], ["true", 0]];

async function check(shell, script, code, out = "", err = "") {
  const { exitCode, stdout, stderr } = await shell.exec(script);
  assert.deepEqual([exitCode, stdout, stderr], [code, out, err], script);
}

test("both stub directories expose all six selected commands with their own scripts", async () => {
  const shell = new Bash({ commands: names });
  assert.deepEqual(shell.getCommandNames(), names);
  for (const dir of dirs) {
    assert.deepEqual((await shell.fs.readdir(dir)).sort(), names);
    for (const name of names) {
      assert.equal(await shell.fs.readFile(dir + "/" + name), "#!/bin/bash\n# Built-in command: " + name + "\n");
    }
    await check(shell, dir + "/alias x=one; " + dir + "/alias x; " + dir + "/unalias x", 0, "alias x='one'\n");
    await check(shell, dir + "/history", 0);
    await check(shell, dir + "/help -s true", 127, "", "bash: -s: command not found\n");
    for (const [name, status] of statuses) {
      await check(shell, dir + "/" + name + " --help $'a\\0b'", status);
    }
  }
});

test("filtering each status stub preserves both direct shell builtins", async () => {
  for (const [selected] of statuses) {
    const shell = new Bash({ commands: [selected] });
    for (const dir of dirs) assert.deepEqual(await shell.fs.readdir(dir), [selected]);
    for (const [name, status] of statuses) {
      for (const prefix of ["", "command ", "builtin "]) {
        await check(shell, prefix + name + " --help", status);
      }
      for (const dir of dirs) {
        const path = dir + "/" + name;
        if (selected === name) await check(shell, path, status);
        else await check(shell, path, 127, "", "bash: " + path + ": No such file or directory\n");
      }
    }
  }
});

test("functions shadow bare words while command and explicit paths keep their status", async () => {
  const shell = new Bash();
  for (const [name, status] of statuses) {
    const define = name + "() { return 7; }; ";
    await check(shell, define + name, 7);
    for (const prefix of ["command ", "/bin/", "/usr/bin/"]) {
      await check(shell, define + prefix + name, status);
    }
  }
});

test("explicit status paths do not emit bare builtin or option hits", async () => {
  const hits = [];
  const shell = new Bash({ coverage: { hit: id => hits.push(id) } });
  await check(shell, "true; /bin/true --help; false; /usr/bin/false --help", 1);
  assert.deepEqual(hits.filter(id => id.startsWith("bash:builtin:") || id.startsWith("cmd:flag:")),
    ["bash:builtin:true", "bash:builtin:false"]);
});

test("suspended path lookup resumes once and propagates each status", async () => {
  const requests = [];
  const stat = async path => {
    requests.push(path);
    return { isFile: true, isDirectory: false, isSymbolicLink: false, mode: 0o644, size: 0, mtime: new Date(0) };
  };
  const filesystem = { stat, lstat: stat, exists: async () => true, readdir: async () => ["false", "true"] };
  const fs = new MountableFs({ mounts: [{ mountPoint: "/bin", filesystem }] });
  const shell = new Bash({ fs, commands: ["false", "true"] });
  await check(shell, "/bin/false || /bin/true", 0);
  assert.deepEqual(requests, ["/false", "/true"]);
});
