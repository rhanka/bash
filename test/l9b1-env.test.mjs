// L9b-1 S1: env listing, option scan, interim command-form error (gate 5), cases 1-8 and 51.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

const WANT_HELP =
  "env - run a program in a modified environment\n\n" +
  "Usage: env [OPTION]... [NAME=VALUE]... [COMMAND [ARG]...]\n\n" +
  "Options:\n" +
  "  -i, --ignore-environment  start with an empty environment\n" +
  "  -u NAME, --unset=NAME     remove NAME from the environment\n" +
  "      --help                display this help and exit\n";

test("env cases 1-3: ignore, pair forms, and unset forms", async () => {
  const b = new Bash();
  for (const [script, want] of [
    ["env -i", ""], ["env -i A=1 B=2", "A=1\nB=2\n"], ["env --ignore-environment X=1", "X=1\n"],
    ["env A=1 -i", "A=1\n"], ["env -i Z=1 A=2 M=3 Z=4", "Z=4\nA=2\nM=3\n"],
    ["env -i =x", "=x\n"], ["env -i 'A B=1'", "A B=1\n"], ["env -i A==b=c", "A==b=c\n"],
    ["env -i A=", "A=\n"], ["env -i é=ü", "é=ü\n"], ['env -i "V=$(printf \'a\\nb\')"', "V=a\nb\n"],
    ["env -i 'A=$HOME' 'B=*'", "A=$HOME\nB=*\n"],
    ["env -i -u A A=1", "A=1\n"], ["env -i -uA A=1", "A=1\n"], ["env -i --unset=A A=1 B=2", "A=1\nB=2\n"],
    ["env -i A=1 -u", "A=1\n"], ["env -i -u", ""], ["env -i --unset= A=1", "A=1\n"],
  ]) {
    const r = await b.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [want, "", 0], script);
  }
  for (const [script, want] of [
    ["A=1; export A B=2; env -u A", "B=2\n"], ["export A=1 B=2; env -uA", "B=2\n"],
    ["export A=1 B=2; env --unset=A", "B=2\n"], ["export A=1; env -ui A=9", "A=9\n"], ["export i=1 B=2; env -ui", "A=0\nB=2\n"],
  ]) assert.deepEqual([(await b.exec(script, { env: { A: "0" }, replaceEnv: true })).stdout], [want], script);
});

test("env cases 4-5, 7-8: errors, --help, redirections, and stdin", async () => {
  const b = new Bash();
  for (const [script, wantErr] of [
    ['env --bogus; echo "[$?]"', "env: unrecognized option '--bogus'\n"],
    ['env -x; echo "[$?]"', "env: invalid option -- 'x'\n"],
    ['env -ix; echo "[$?]"', "env: invalid option -- 'x'\n"],
    ['env --; echo "[$?]"', "env: unrecognized option '--'\n"],
    ['env -i --unset; echo "[$?]"', "env: unrecognized option '--unset'\n"],
    ['env -i -é; echo "[$?]"', "env: invalid option -- 'é'\n"],
    ['env -i A=1 --bogus B=2; echo "[$?]"', "env: unrecognized option '--bogus'\n"],
  ]) {
    const r = await b.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["[1]\n", wantErr, 0], script);
  }
  assert.equal((await b.exec("env -i -iu A=1")).stdout, "A=1\n");
  const helpOut = (await b.exec("env --help")).stdout;
  assert.equal(helpOut, WANT_HELP);
  for (const s of ["env -i --help", "env --bogus --help", "env -u --help"]) assert.equal((await b.exec(s)).stdout, helpOut, s);
  assert.equal((await b.exec('env -i A=1 > out.txt; echo "[$?]"; cat out.txt')).stdout, "[0]\nA=1\n");
  assert.equal((await b.exec("env -i A=1 >&2")).stderr, "A=1\n");
  assert.equal((await b.exec("echo in | env -i A=1")).stdout, "A=1\n");
  assert.equal((await b.exec("env -i B=2; cat", { stdin: "s\n" })).stdout, "B=2\ns\n");
});

test("env case 51 & L9b-1 S4: exported-only listing, lone dash, and command form", async () => {
  const b = new Bash();
  const opts = { env: { A: "1" }, replaceEnv: true };
  for (const [script, want] of [
    ["B=2; export C=3; env", "A=1\nC=3\n"], ["X=5 env", "A=1\nX=5\n"],
    ["B=2; export C=3; env -u A D=4", "C=3\nD=4\n"],
    ['export C=3; C=(x y); B=2; env; echo "[$?]"', "A=1\n[0]\n"],
    ['env - B=2; echo "[$?]"', "B=2\n[0]\n"], ["env B=2 -", "B=2\n"], ['env -; echo "[$?]"', "[0]\n"],
  ]) {
    const r = await b.exec(script, opts);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [want, "", 0], script);
  }
  for (const [script, want] of [
    ["env echo hi", ["hi\n", "", 0]],
    ["env -i A=1 nosuch", ["", "bash: nosuch: command not found\n", 127]],
    ["echo in | env A=1 -u B cat", ["in\n", "", 0]],
    ["env echo --help", [WANT_HELP, "", 0]],
    ["env A=1 bash -c 'echo \"[$A]\"'", ["[1]\n", "", 0]],
    ["env -i A=1 env", ["A=1\n", "", 0]],
    ["export Q=1; env - bash -c 'echo \"[$Q]\"'", ["[]\n", "", 0]],
  ]) {
    const r = await b.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], want, script);
  }
  const lim = await new Bash({ executionLimits: { maxExecDepth: 2 } }).exec("env env env echo x");
  assert.equal(lim.exitCode, 126);
  assert.equal(lim.stderr, "bash: maximum nested execution depth (2) exceeded\n");
  assert.deepEqual([(await b.exec("env --bogus echo")).stderr, (await b.exec("env --bogus echo")).exitCode], ["env: unrecognized option '--bogus'\n", 1]);
  const helpBefore = await b.exec("env --help echo");
  assert.equal(helpBefore.exitCode, 0);
  assert.equal(helpBefore.stdout, WANT_HELP);
});
