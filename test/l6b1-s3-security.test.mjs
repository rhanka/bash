// L6b-1 S3 security gate (§7.5): alias expansion adds no host surface, and
// prototype-like alias/variable names stay ordinary keys with a null-prototype env.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, defineCommand } from "@sentropic/bash";

test("S3: __proto__ and constructor alias names are ordinary names and env stays null-prototype", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const r = await bash.exec(
    "alias __proto__='echo P'; alias constructor='echo C'; alias __proto__; alias constructor; " +
      "shopt -s expand_aliases; __proto__; constructor; __proto__=v; constructor=c; echo $constructor",
  );
  assert.equal(r.exitCode, 0, r.stderr);
  assert.equal(r.stdout, "alias __proto__='echo P'\nalias constructor='echo C'\nP\nC\nc\n");
  assert.equal(Object.getPrototypeOf(r.env), null);
  assert.equal(r.env.BASH_ALIAS___proto__, "echo P");
  assert.equal(r.env.BASH_ALIAS_constructor, "echo C");
  assert.equal(r.env.__proto__, "v");
});

test("S3: an alias naming a custom command resolves exactly like the direct name (no new host surface)", async () => {
  let calls = 0;
  const hostcmd = defineCommand("hostcmd", async () => {
    calls += 1;
    return { stdout: "host\n", stderr: "", exitCode: 0 };
  });
  const granted = new Bash({ executionLimitProfile: "normal", customCommands: [hostcmd] });
  const r1 = await granted.exec("shopt -s expand_aliases; alias hc='hostcmd'; hc; echo rc:$?");
  assert.equal(r1.stdout, "host\nrc:0\n");
  assert.equal(calls, 1);

  const ungranted = new Bash({ executionLimitProfile: "normal" });
  const r2 = await ungranted.exec("shopt -s expand_aliases; alias hc='hostcmd'; hc; echo rc:$?");
  assert.equal(r2.stdout, "rc:127\n");
  assert.equal(r2.stderr, "bash: hostcmd: command not found\n");
  assert.equal(calls, 1);
});

test("S3: alias text cannot reach host files that direct commands cannot reach", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const r = await bash.exec(
    "shopt -s expand_aliases; alias rd='cat /etc/hostname'; rd; echo rc:$?; cat /etc/hostname; echo direct:$?",
  );
  assert.equal(r.stdout, "rc:1\ndirect:1\n");
  assert.ok(!r.stderr.includes("localhost"));
  assert.equal((await bash.exec("echo alive")).stdout, "alive\n");
});

test("S3: self-amplifying alias chains stop at the active set instead of growing without bound", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const r = await bash.exec(
    "shopt -s expand_aliases; alias grow='grow grow'; grow; echo rc:$?; alias a='b'; alias b='a'; a; echo rc2:$?",
  );
  assert.equal(r.stdout, "rc:127\nrc2:127\n");
  assert.equal(r.stderr, "bash: grow: command not found\nbash: a: command not found\n");
  assert.equal((await bash.exec("echo alive")).stdout, "alive\n");
});
