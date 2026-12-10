import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash, getCommandNames } from "../host/index.js";
import { Instance } from "../host/core/instance.js";
import { internal, module } from "./kt.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
async function runCaseSteps(file) {
  const c = JSON.parse(readFileSync(path(`cases/l9b-s1/${file}`), "utf8"));
  const hits = [];
  const options = { executionLimitProfile: "normal", coverage: { hit: (f) => hits.push(f) } };
  if (c.files) {
    options.files = Object.fromEntries(Object.entries(c.files).map(([p, v]) => [p, typeof v === "string" ? v : { content: v.content, mode: v.mode }]));
  }
  if (c.env) options.env = c.env;
  if (c.cwd) options.cwd = c.cwd;
  const bash = new Bash(options);
  const results = [];
  for (const s of c.steps) results.push(await bash.exec(s.script));
  return { results, hits };
}
const triples = (results) => results.map((r) => [r.stdout, r.stderr, r.exitCode]);

test("l9b-s1/03-dirname-plain, 04-dirname-roots, 05-dirname-scan, 20-dirname-zero-five (P-L9b-1)", async () => {
  const plain = await runCaseSteps("03-dirname-plain.case.json");
  assert.deepEqual(triples(plain.results), [
    ["/a/b\n", "", 0], ["relative\n", "", 0], [".\n", "", 0], [".\n", "", 0], ["a/\n", "", 0],
    [".\n", "", 0], [".\n", "", 0], [".\n", "", 0], [".\n", "", 0], ["..\n", "", 0],
    ["a\nc\n.\n", "", 0], ["a\\b\n", "", 0], ["//a/\n", "", 0],
  ]);
  const dash = await runCaseSteps("23-dirname-dash-word.case.json");
  assert.deepEqual(triples(dash.results), [[".\n", "", 0]]);
  const roots = await runCaseSteps("04-dirname-roots.case.json");
  assert.deepEqual(triples(roots.results), [["/\n", "", 0], ["/\n", "", 0], ["/\n", "", 0]]);
  const scan = await runCaseSteps("05-dirname-scan.case.json");
  assert.deepEqual(triples(scan.results), [
    ["/a\0/\0", "", 0], ["a\0", "", 0], ["-a\n", "", 0],
    ["", "dirname: unrecognized option '--bogus'\n", 1],
    ["", "dirname: invalid option -- 'x'\n", 1],
    ["", "dirname: missing operand\n", 1],
  ]);
  const zero = await runCaseSteps("20-dirname-zero-five.case.json");
  assert.deepEqual(triples(zero.results), [["a\0c\0e/f\0.\0i\0", "", 0]]);
});
test("l9b-s1/06-printenv-list and 08-printenv-export-set (P-L9b1-1)", async () => {
  const listing = "HOME=/home/user\nPATH=/usr/bin:/bin\nPWD=/home/user\nOLDPWD=/home/user\nMYA=1\nMYB=two\n";
  const list = await runCaseSteps("06-printenv-list.case.json");
  assert.deepEqual(triples(list.results), [
    ["1\ntwo\n", "", 0], ["/home/user\n", "", 0], ["", "", 1], ["", "", 1],
  ]);
  const bare = await runCaseSteps("24-printenv-list-bare.case.json");
  assert.deepEqual(triples(bare.results), [[listing, "", 0]]);
  const exp = await runCaseSteps("08-printenv-export-set.case.json");
  const base = "HOME=/home/user\nPATH=/usr/bin:/bin\nPWD=/home/user\nOLDPWD=/home/user\n";
  assert.deepEqual(triples(exp.results), [
    ["[1]\n", "", 0], [base, "", 0], ["3\n", "", 0], [`${base}U=3\n`, "", 0],
  ]);
});
test("l9b-s1/09-printenv-scan (P-L9b-2)", async () => {
  const scan = await runCaseSteps("09-printenv-scan.case.json");
  assert.deepEqual(triples(scan.results), [
    ["1\0", "", 0], ["1\0two\0", "", 0], ["1\0two\0done\n", "", 0],
    ["", "printenv: unrecognized option '--bogus'\n", 1],
    ["", "printenv: invalid option -- 'x'\n", 1],
    ["1\n", "", 0],
  ]);
});
test("l9b-s1 direct edges: bundles and arrays", async () => {
  const bash = new Bash({ cwd: "/home/user", files: { "/home/user/adir/f": "x\n" } });
  const run = async (s) => {
    const r = await bash.exec(s);
    return [r.stdout, r.stderr, r.exitCode];
  };
  assert.deepEqual(await run("dirname -zz a/b"), ["a\0", "", 0]);
  assert.deepEqual(await run("MYA=1 printenv -00 MYA"), ["1\0", "", 0]);
  assert.deepEqual(await run("arr=(x y); export arr; printenv arr; echo \"[$?]\""), ["[1]\n", "", 0]);
  const listing = await run("arr=(x y); printenv");
  assert.ok(!listing[0].includes("arr="));
});
test("l9b-s1 registry: command names and coverage features", async () => {
  const expected = ["basename", "cat", "clear", "cut", "dirname", "echo", "egrep", "env", "fgrep", "grep", "head", "hostname", "ls", "printenv", "printf", "pwd", "tail", "wc", "whoami"];
  assert.deepEqual(getCommandNames(), expected);
  assert.deepEqual(new Bash().getCommandNames(), expected);
  assert.deepEqual(new Bash({ commands: ["dirname"] }).getCommandNames(), ["dirname"]);
  const { engine } = new Instance(module, internal());
  engine.configure(256n << 20n);
  const names = engine.coverageFeatures();
  assert.deepEqual([names.length, new Set(names).size], [225, 225]);
});
