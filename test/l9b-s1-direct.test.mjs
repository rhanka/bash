import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash, getCommandNames } from "../host/index.js";
import { Instance } from "../host/core/instance.js";
import { evaluateCase } from "../harness/parity/replay.mjs";
import sentropic from "../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../harness/parity/validate.mjs";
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
  for (const s of c.steps) {
    const opts = {};
    if (s.env) opts.env = s.env;
    if (s.replaceEnv) opts.replaceEnv = s.replaceEnv;
    results.push(await bash.exec(s.script, opts));
  }
  return { results, hits, bash };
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
test("l9b-s1/13-which-slash and 17-cwd-relative (P-L9b-3)", async () => {
  const slash = await runCaseSteps("13-which-slash.case.json");
  assert.deepEqual(triples(slash.results), [
    ["/home/user/mytool\n", "", 0], ["./mytool\n", "", 0], ["/usr/bin/cat\n", "", 0], ["", "", 1], ["./mytool\n", "", 0],
  ]);
  const cwd = await runCaseSteps("17-cwd-relative.case.json");
  assert.deepEqual(triples(cwd.results), [["../d\n", "", 0], [".\n", "", 0], ["../mytool\n", "", 0]]);
  // Final fs after the Group D steps: `which` writes nothing, fixtures intact.
  assert.deepEqual((await slash.bash.fs.readdir("/home/user")).sort(), ["mytool", "notexec"]);
  assert.equal(await slash.bash.fs.readFile("/home/user/mytool"), "x\n");
  assert.equal((await slash.bash.fs.stat("/home/user/mytool")).mode, 0o755);
  assert.equal((await slash.bash.fs.stat("/home/user/notexec")).mode, 0o644);
  assert.deepEqual((await cwd.bash.fs.readdir("/home/user")).sort(), ["d", "mytool"]);
  assert.equal(await cwd.bash.fs.readFile("/home/user/d/f"), "x\n");
  assert.equal(await cwd.bash.fs.readFile("/home/user/mytool"), "x\n");
  assert.equal((await cwd.bash.fs.stat("/home/user/mytool")).mode, 0o755);
});
test("l9b-s1 Group D negative controls (P-L9b-3): emptied exclusions fail", async () => {
  const { cases } = loadCases(path("cases/l9b-s1"));
  for (const id of ["l9b-s1/13-which-slash", "l9b-s1/17-cwd-relative"]) {
    const entry = cases.find((c) => c.id === id);
    const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: path("cases/l9b-s1"), exclusions: { cases: {}, divergences: {} } });
    assert.equal(o.status, "failed", `${id}: ${o.message}`);
  }
});
test("l9b-s1/12-which-path (all steps strict)", async () => {
  const { results } = await runCaseSteps("12-which-path.case.json");
  assert.deepEqual(triples(results), [
    ["", "", 1], ["/home/user/mytool\n", "", 0], ["", "", 1], ["/usr/bin/cat\n", "", 0],
    ["", "", 1], ["/usr/bin/echo\n", "", 0], ["/usr/bin/printf\n", "", 0],
  ]);
});
test("l9b-s1/25-which-unset-path (PATH absent or empty falls back)", async () => {
  const { results, bash } = await runCaseSteps("25-which-unset-path.case.json");
  assert.deepEqual(triples(results), [
    ["/usr/bin/cat\n", "", 0], ["", "", 1], ["/usr/bin/cat\n", "", 0], ["/home/user/mytool\n", "", 0],
  ]);
  // Exact step envs from the oracle snapshot: PATH is genuinely absent in
  // step 1, so its hit can only come from the fallback. Step 2 is the
  // negative control (a PATH without cat fails, so the fallback is not
  // unconditional), step 3 pins the empty-PATH row, step 4 shows a given
  // PATH is the one consulted.
  assert.deepEqual(results.map((r) => ({ ...r.env })), [
    { HOME: "/home/user", "?": "0" },
    { HOME: "/home/user", PATH: "/nonexistent", "?": "1" },
    { HOME: "/home/user", PATH: "", "?": "0" },
    { HOME: "/home/user", PATH: "/home/user", "?": "0" },
  ]);
  // Final fs: `which` writes nothing, fixtures intact.
  assert.deepEqual((await bash.fs.readdir("/home/user")).sort(), ["mytool", "notexec"]);
  assert.equal(await bash.fs.readFile("/home/user/mytool"), "x\n");
  assert.equal((await bash.fs.stat("/home/user/mytool")).mode, 0o755);
  assert.equal((await bash.fs.stat("/home/user/notexec")).mode, 0o644);
});
test("l9b-s1/02-coverage flag hits", async () => {
  const { hits } = await runCaseSteps("02-coverage.case.json");
  assert.ok(hits.includes("cmd:flag:which:-a"));
  assert.ok(hits.includes("cmd:flag:which:-s"));
});
test("l9b-s1 direct edges: bundles, double slash, directory candidate, arrays", async () => {
  const bash = new Bash({ cwd: "/home/user", files: { "/home/user/adir/f": "x\n" } });
  const run = async (s) => {
    const r = await bash.exec(s);
    return [r.stdout, r.stderr, r.exitCode];
  };
  assert.deepEqual(await run("dirname -zz a/b"), ["a\0", "", 0]);
  assert.deepEqual(await run("MYA=1 printenv -00 MYA"), ["1\0", "", 0]);
  assert.deepEqual(await run("PATH=/usr/bin/ which cat"), ["/usr/bin//cat\n", "", 0]);
  assert.deepEqual(await run("PATH=/home/user which adir"), ["", "", 1]);
  assert.deepEqual(await run("which -a /usr/bin/cat"), ["/usr/bin/cat\n", "", 0]);
  assert.deepEqual(await run("arr=(x y); export arr; printenv arr; echo \"[$?]\""), ["[1]\n", "", 0]);
  const listing = await run("arr=(x y); printenv");
  assert.ok(!listing[0].includes("arr="));
});
test("l9b-s1 registry: command names and coverage features", async () => {
  const expected = ["awk", "base64", "basename", "bash", "cat", "chmod", "clear", "column", "comm", "cp", "cut", "date", "diff", "dirname", "echo", "egrep", "env", "expand", "expr", "fgrep", "find", "fold", "grep", "head", "hostname", "join", "ln", "ls", "md5sum", "mkdir", "mktemp", "mv", "nl", "paste", "printenv", "printf", "pwd", "readlink", "rev", "rm", "rmdir", "sed", "seq", "sh", "sha1sum", "sha256sum", "sleep", "sort", "stat", "tac", "tail", "tee", "time", "timeout", "touch", "tr", "unexpand", "uniq", "wc", "which", "whoami", "xargs", "yes"];
  assert.deepEqual(getCommandNames(), expected);
  assert.deepEqual(new Bash().getCommandNames(), expected);
  assert.deepEqual(new Bash({ commands: ["which"] }).getCommandNames(), ["which"]);
  assert.deepEqual(new Bash({ commands: ["dirname"] }).getCommandNames(), ["dirname"]);
  const { engine } = new Instance(module, internal());
  engine.configure(256n << 20n);
  const names = engine.coverageFeatures();
  assert.deepEqual([names.length, new Set(names).size], [391, 391]);
  assert.deepEqual(names.slice(-9, -7), ["cmd:flag:which:-a", "cmd:flag:which:-s"]);
});
