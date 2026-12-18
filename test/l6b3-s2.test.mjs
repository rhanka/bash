import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Bash, MountableFs } from "../host/index.js";

const cd = "cd: cd [-L|-P] [dir]\n";
const missing = word => "bash: help: no help topics match `" + word +
  "'.  Try `help help' or `man -k " + word + "' or `info " + word + "'.\n";

async function check(shell, script, out, err = "", status = 0) {
  const { stdout, stderr, exitCode } = await shell.exec(script);
  assert.deepEqual([stdout, stderr, exitCode], [out, err, status], script);
}

test("shell fallback, function precedence and explicit command filtering", async () => {
  const shell = new Bash({ commands: ["echo"] });
  await check(shell, "help -s cd; command help -s cd; builtin help -s cd", cd.repeat(3));
  await check(shell, "/bin/help -s cd", "", "bash: /bin/help: No such file or directory\n", 127);
  await check(shell, "help() { echo shadow; }; help; command help -s cd", "shadow\n" + cd);
  const enabled = new Bash();
  await check(enabled, "which help; type help; command -v help", "/usr/bin/help\nhelp is a shell builtin\nhelp\n");
  await check(enabled, "env help -s cd", cd);
});

test("explicit help passes a single literal command word and the help option", async () => {
  const shell = new Bash();
  for (const dir of ["/bin", "/usr/bin"]) {
    await check(shell, dir + "/help -s true", "", "bash: -s: command not found\n", 127);
    await check(shell, dir + "/help echo ignored", "--help\n");
    await check(shell, dir + "/help 'echo ok; echo x'", "", "bash: echo ok; echo x: command not found\n", 127);
    await check(shell, dir + "/help help", "", "bash: help: --: invalid option\n", 2);
  }
  const shallow = new Bash({ executionLimits: { maxExecDepth: 1 } });
  const limited = await shallow.exec("env /bin/help echo");
  assert.equal(limited.exitCode, 126);
  assert.match(limited.stderr, /nested execution depth/);
});

test("suspended VFS lookup delegates exactly once", async () => {
  const seen = [];
  const stat = async path => {
    seen.push(path);
    return { isFile: true, isDirectory: false, isSymbolicLink: false, mode: 0o644, size: 0, mtime: new Date(0) };
  };
  const filesystem = { stat, lstat: stat, exists: async () => true, readdir: async () => ["help"] };
  const fs = new MountableFs({ mounts: [{ mountPoint: "/bin", filesystem }] });
  await check(new Bash({ fs }), "/bin/help -s true", "", "bash: -s: command not found\n", 127);
  assert.equal(seen.filter(path => path === "/help").length, 1);
});

test("ordered patterns, interleaved options, repeated topics and literal misses", async () => {
  const shell = new Bash();
  await check(shell, "help cd -ss 'c?' -- -x cd", cd.repeat(3), missing("-x"), 1);
  await check(shell, "help -s cd -sx", "", "bash: help: -x: invalid option\n", 2);
  await check(shell, "help -s '-' 'c[d]' '' cd", cd, missing("-") + missing("c[d]") + missing(""), 1);
  await check(shell, "help -s cd unknown true 2>&1", cd + "true: true\n" + missing("unknown"), "", 1);
  await check(shell, "help -s $'a\\0b'", "", missing("a\0b"), 1);
});

test("the entire reply must fit before either stream is emitted", async () => {
  for (const script of ["help", "/bin/help", "help '*' cd", "help -s cd unknown", "help -x"]) {
    const { stdout, stderr, exitCode } = await new Bash().exec(script);
    const size = Buffer.byteLength(stdout + stderr);
    const capped = maxOutputSize => new Bash({ executionLimits: { maxOutputSize } });
    await check(capped(size), script, stdout, stderr, exitCode);
    for (const cap of [1, size - 1]) {
      const r = await capped(cap).exec(script);
      assert.equal(r.exitCode, 126, script);
      assert.equal(r.stdout, "");
      assert.match(r.stderr, /maxOutputSize/);
      assert.doesNotMatch(r.stderr, /no help topics|invalid option/);
    }
  }
});

function tiny(limits = {}, onYield = () => {}) {
  return new Bash({
    executionLimits: limits,
    [Symbol.for("@sentropic/bash.internal")]: { onEngine({ Fiber }) {
      const run = Fiber.prototype.run;
      Fiber.prototype.run = function () {
        const result = run.call(this, 1n);
        if (result.tag === "out-of-fuel") onYield();
        return result;
      };
    } },
  });
}

test("tiny fuel resumes options, long patterns, repeated full output and diagnostics", async () => {
  let yields = 0;
  const shell = tiny({}, () => yields++);
  const snapshot = new URL("./cases/l6b3-s2/05-topics-full.snap.json", import.meta.url);
  const all = JSON.parse(readFileSync(snapshot)).steps[0].stdout;
  await check(shell, "help " + "'*' ".repeat(8), all.repeat(8));
  await check(shell, "help -" + "s".repeat(5000) + " 'c" + "*".repeat(5000) + "d'", cd + "command: command [-pVv] command [arg ...]\n");
  const word = "x".repeat(5000);
  const errors = missing(word).repeat(3);
  await check(tiny({ maxOutputSize: errors.length }), "help " + (word + " ").repeat(3), "", errors, 1);
  assert.ok(yields > 16);
});

test("pattern work is metered and a cancelled shell remains usable", async () => {
  const limited = await tiny({ maxWorkUnits: 500 }).exec("help " + "'*' ".repeat(20));
  assert.equal(limited.exitCode, 126);
  assert.match(limited.stderr, /work/i);
  assert.equal(limited.stdout, "");
  const controller = new AbortController();
  let yields = 0;
  const shell = tiny({}, () => { if (++yields === 20) controller.abort(); });
  const result = await shell.exec("help " + "'*' ".repeat(80), { signal: controller.signal });
  assert.equal(result.exitCode, 124);
  await check(shell, "help -s cd", cd);
});

test("explicit path flags and delegation survive tiny fuel", async () => {
  const shell = tiny();
  const snapshot = new URL("./cases/l6b3-s2/91-help-path.snap.json", import.meta.url);
  await check(shell, "/usr/bin/help", JSON.parse(readFileSync(snapshot)).steps[0].stdout);
  const args = " ignored".repeat(200);
  await check(shell, "/bin/help echo" + args, "--help\n");
  const usage = "help - display available commands\n\nUsage: help [command]\n\nOptions:\n" +
    "  -h, --help    Show this help message\n\nIf a command name is provided, shows help for that command.\n" +
    "Otherwise, lists all available commands.\n";
  await check(shell, "/bin/help echo -h" + args, usage);
  await check(shell, "/usr/bin/help --help", usage);
  await check(shell, "help -s -é", "", "bash: help: -é: invalid option\n", 2);
});
