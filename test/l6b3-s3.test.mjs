import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, MountableFs, defineCommand } from "../host/index.js";

const names = ["alias", "history", "unalias"];

async function check(bash, script, stdout = "", stderr = "", exitCode = 0) {
  const result = await bash.exec(script);
  assert.deepEqual([result.stdout, result.stderr, result.exitCode], [stdout, stderr, exitCode], script);
}

test("each shell selects both stub directories and the POST actions independently", async () => {
  for (const selected of names) {
    const bash = new Bash({ commands: [selected] });
    assert.deepEqual(bash.getCommandNames(), [selected]);
    for (const dir of ["/bin", "/usr/bin"]) {
      assert.deepEqual(await bash.fs.readdir(dir), [selected]);
      assert.equal(await bash.fs.readFile(dir + "/" + selected),
        "#!/bin/bash\n# Built-in command: " + selected + "\n");
    }
    for (const name of names) {
      const args = name === "unalias" ? " -a" : "";
      for (const prefix of ["", "command ", "builtin ", "/bin/", "/usr/bin/"]) {
        const script = prefix + name + args;
        if (name === selected) await check(bash, script);
        else if (prefix.startsWith("/")) {
          await check(bash, script, "", `bash: ${prefix}${name}: No such file or directory\n`, 127);
        } else {
          await check(bash, script, "", `bash: ${name}: command not found\n`, 127);
        }
      }
    }
  }
});

test("which sees standard paths and type keeps the shell builtins", async () => {
  await check(new Bash(), "which alias history unalias; type alias history unalias",
    names.map(n => "/usr/bin/" + n + "\n").join("") +
    names.map(n => n + " is a shell builtin\n").join(""));
});

test("explicit paths, command and builtin share state after function resolution", async () => {
  const bash = new Bash();
  await check(bash, [
    "alias() { echo function; }", "alias x=shadow", "command alias x=one",
    "/usr/bin/alias x", "/bin/alias x=two", "builtin alias x",
    "/usr/bin/unalias x", "command alias x",
  ].join("; "), "function\nalias x='one'\nalias x='two'\n", "alias: x: not found\n", 1);
  await check(bash, "unalias() { echo function; }; alias a=b; unalias a; command unalias a; alias",
    "function\n");
  await check(bash, `BASH_HISTORY='["a","b"]'; history() { echo function; }; history; command history 1; /bin/history -c; builtin history`,
    "function\n    2  b\n");
  await check(new Bash({ commands: [] }), "alias() { return 7; }; alias", "", "", 7);
});

test("a custom path can call the original without a second host call", async () => {
  let calls = 0;
  const command = defineCommand("history", async (args, ctx) => {
    calls++;
    const original = await ctx.origCommand(args);
    return { stdout: "custom\n" + original.stdout, stderr: original.stderr, exitCode: original.exitCode };
  });
  const bash = new Bash({ customCommands: [command], env: { BASH_HISTORY: '["one"]' } });
  await check(bash, "/bin/history; builtin history", "custom\n    1  one\n    1  one\n");
  assert.equal(calls, 1);
});

test("shells and nested scopes keep their own aliases and history", async () => {
  const a = new Bash({ env: { BASH_ALIAS_key: "first", BASH_HISTORY: '["first"]' } });
  const b = new Bash({ env: { BASH_ALIAS_key: "other", BASH_HISTORY: '["other"]' } });
  await check(a, "(/bin/unalias -a; /bin/history -c); alias key; history",
    "alias key='first'\n    1  first\n");
  await check(a, "/bin/unalias -a; /usr/bin/history -c; alias; history");
  await check(b, "/bin/alias; /usr/bin/history", "alias key='other'\n    1  other\n");
  await check(a, "env history 1; env /bin/alias key", "    1  first\nalias key='first'\n");
  await check(new Bash({ commands: ["env"] }), "env history", "", "bash: history: command not found\n", 127);
});

test("flag coverage is unique and explicit paths do not count as bare builtin words", async () => {
  const hits = [];
  const bash = new Bash({ coverage: { hit: name => hits.push(name) } });
  await check(bash, "alias x=y; command unalias -a; /bin/unalias -a; /usr/bin/history -c; history");
  assert.deepEqual(hits.filter(h => h.startsWith("bash:builtin:") || h.startsWith("cmd:flag:")), [
    "bash:builtin:alias", "bash:builtin:command", "bash:builtin:unalias", "cmd:flag:unalias:-a",
    "cmd:flag:unalias:-a", "bash:builtin:history",
  ]);
});

test("explicit paths preserve missing operand errors, binary history and output limits", async () => {
  const bash = new Bash();
  await check(bash, "/bin/unalias absent", "", "unalias: absent: not found\n", 1);
  await check(bash, "/bin/alias absent", "", "alias: absent: not found\n", 1);
  await check(bash, String.raw`BASH_HISTORY='["a\u0000b"]'; /bin/history`, "    1  a\0b\n");
  for (const script of ["alias a=b; /bin/alias a", "BASH_HISTORY='[1]'; /usr/bin/history"]) {
    const limited = new Bash({ executionLimits: { maxOutputSize: 1 } });
    const result = await limited.exec(script);
    assert.equal(result.exitCode, 126);
    assert.match(result.stderr, /maxOutputSize/);
    await check(limited, "/bin/unalias -a");
  }
});

test("a suspended path lookup resumes once before changing fiber state", async () => {
  const requests = [];
  const stat = async path => {
    requests.push(path);
    return { isFile: true, isDirectory: false, isSymbolicLink: false, mode: 0o644, size: 0, mtime: new Date(0) };
  };
  const filesystem = { stat, lstat: stat, exists: async () => true, readdir: async () => names };
  const fs = new MountableFs({ mounts: [{ mountPoint: "/bin", filesystem }] });
  const bash = new Bash({ fs, commands: names, env: { BASH_HISTORY: '["one"]' } });
  await check(bash, "/bin/alias x=yes; alias x; /bin/unalias x; alias; /bin/history -c; history",
    "alias x='yes'\n");
  assert.deepEqual(requests, ["/alias", "/unalias", "/history"]);
});

test("a custom command cannot restore a filtered builtin via origCommand", async () => {
  const history = defineCommand("history", async (args, ctx) => {
    const original = await ctx.origCommand(args);
    return { stdout: "custom\n", stderr: original.stderr, exitCode: original.exitCode };
  });
  const bash = new Bash({ commands: [], customCommands: [history] });
  await check(bash, "history", "custom\n", "bash: history: command not found\n", 127);
  await check(bash, "builtin history", "", "bash: history: command not found\n", 127);
});

test("help preserves every unalias -a hit and the V45 history exception", async () => {
  const hits = [];
  const bash = new Bash({ coverage: { hit: name => hits.push(name) } });
  for (const prefix of ["", "command ", "builtin ", "/bin/", "/usr/bin/"]) {
    hits.length = 0;
    const result = await bash.exec(`${prefix}unalias -a --help -a; ${prefix}history --help -c`);
    assert.equal(result.exitCode, 0);
    assert.equal(result.stderr, "");
    assert.deepEqual(hits.filter(h => h.startsWith("cmd:flag:")), [
      "cmd:flag:unalias:-a", "cmd:flag:unalias:-a",
    ], prefix);
  }
});

test("help requires an enabled command and enough space for the entire reply", async () => {
  const filtered = new Bash({ commands: [] });
  for (const name of names) {
    await check(filtered, name + " --help", "", `bash: ${name}: command not found\n`, 127);
    const { stdout } = await new Bash().exec(name + " --help");
    const size = Buffer.byteLength(stdout);
    for (const prefix of ["", "/usr/bin/"]) {
      const script = prefix + name + " --help";
      await check(new Bash({ executionLimits: { maxOutputSize: size } }), script, stdout);
      for (const maxOutputSize of [1, size - 1]) {
        const limited = new Bash({ executionLimits: { maxOutputSize } });
        const result = await limited.exec(script);
        assert.equal(result.exitCode, 126, script);
        assert.equal(result.stdout, "", script);
        assert.match(result.stderr, /maxOutputSize/);
      }
    }
  }
});
