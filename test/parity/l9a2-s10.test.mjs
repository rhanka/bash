import { readFileSync } from "node:fs";
import { Bash as BrowserBash } from "../../host/browser.js";
import { bash, InMemoryFs } from "../kt.mjs";
import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash, defineCommand, MountableFs } from "../../host/index.js";
import { filterTraceEvent } from "../../harness/parity/run.mjs";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter: sentropic,
  casesDir: path("../cases/l9a2-s10"),
  snapshotsDir: path("../cases/l9a2-s10"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l9a2-s10.json"),
});

function probe(options) {
  const last = {};
  const shell = bash(options, {
    onEngine({ Fiber }) {
      for (const name of ["run", "resume"]) {
        const original = Fiber.prototype[name];
        Fiber.prototype[name] = function (...args) {
          const result = name === "run" ? original.call(this, 1n) : original.apply(this, args);
          if (result.tag === "done") Object.assign(last, { status: result.val.status, limit: result.val.limitName });
          return result;
        };
      }
    },
  });
  return { shell, last };
}

test("48b preserves samples and nested trace order at fuel one and in the browser", async () => {
  const fixture = JSON.parse(readFileSync(path("../cases/l9a2-s10/48b-actions.case.json")));
  await BrowserBash.precompile(readFileSync(path("../../dist/js/kernel/kernel.core.wasm")));
  for (const create of [(opts) => probe(opts).shell, (opts) => new BrowserBash(opts)]) {
    const events = [];
    const b = create({ cwd: fixture.cwd, files: fixture.files, trace: (e) => events.push(filterTraceEvent(e)) });
    const r = await b.exec(fixture.steps[0].script);
    assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "sync\n1\nqueued\nd/leaf\n", ""]);
    assert.equal(await b.fs.readFile("/work/log"), "sync\nqueued\n");
    assert.equal(await b.fs.readFile("/work/d/leaf"), "zzz");
    assert.deepEqual(events.map((e) => e.name), ["summary", "searchPath", "summary", "searchPath"]);
    const d = events[0].details;
    assert.deepEqual([d.readdirCalls, d.statCalls, d.evalCalls, d.nodeCount, d.batchCount, d.earlyPrunes], [1,3,5,3,2,1]);
    assert.deepEqual(events.filter((e) => e.name === "searchPath").map((e) => [e.details.path, e.details.resultsFound]),
      [["d", 3], ["d/leaf", 1]]);
  }
});

test("49 stops on aggregate caps before a later command or queued mutation", async () => {
  const files = Object.fromEntries(Array.from({ length: 32 }, (_, i) => ["/w/d/f" + i, "x"]));
  for (const [limit, cap, action] of [
    ["maxExecDepth", 2, "-exec sh -c 'true' ;"],
    ["maxCommandCount", 2, "-exec true ;"],
    ["maxOutputSize", 5, "-exec echo 1234 ;"],
    ["maxArrayElements", 33, "-exec true {} +"],
    ["maxStringLength", 154, "-exec true {} +"],
  ]) {
    const cmd = action.replace(";", "\\;");
    const root = cmd.endsWith("+") ? "d -type f" : "d/f0";
    for (const diff of [0, 1]) {
      const { shell, last } = probe({ files, cwd: "/w", executionLimits: { [limit]: cap - diff } });
      const later = diff ? " -exec touch late {} +" : "";
      const result = await shell.exec("find " + root + " " + cmd + later);
      assert.equal(result.exitCode, diff ? 126 : 0, limit + " " + result.stderr);
      if (diff) {
        assert.deepEqual(last, { status: "limit-exceeded", limit });
        assert.equal(await shell.fs.exists("/w/late"), false);
      }
    }
  }
});

test("49 abort while a child is suspended discards later actions and nonempty queues", async () => {
  const ac = new AbortController();
  const hang = defineCommand("hang", () => {
    ac.abort();
    return new Promise(() => {});
  });
  const b = new Bash({ cwd: "/w", files: { "/w/a": "a" }, customCommands: [hang] });
  const result = await b.exec("find a -exec touch queued {} + -exec hang \\; -exec touch late \\;", { signal: ac.signal });
  assert.equal(result.exitCode, 124);
  assert.equal((await b.exec("find .")).stdout, ".\n./a\n");
});

test("49 a denied mount cannot supply a child or leak file data", async () => {
  const volume = new InMemoryFs({ "/a": "secret", "/no": "secret" });
  const fs = new MountableFs({ mounts: [{ mountPoint: "/w", filesystem: volume }] });
  const lstat = fs.lstat.bind(fs);
  fs.lstat = async (name) => {
    if (name === "/w/no") throw Object.assign(new Error("EACCES: denied"), { code: "EACCES" });
    return lstat(name);
  };
  let reads = 0;
  fs.readFileBuffer = async () => {
    reads++;
    throw Object.assign(new Error("EACCES: denied"), { code: "EACCES" });
  };
  const { shell } = probe({ fs, cwd: "/w" });
  const denied = await shell.exec("find no -exec echo '{}' +");
  assert.deepEqual([denied.exitCode, denied.stdout, denied.stderr, reads], [1, "", "find: no: Permission denied\n", 0]);
  const r = await shell.exec("find a -exec cat '{}' \\;");
  assert.deepEqual([r.exitCode, r.stdout, r.stderr, reads], [1, "", "cat: a: No such file or directory\n", 1]);
});

test("49 large words, empty arguments and literal braces survive yield and substitution", async () => {
  const { shell } = probe({ cwd: "/w", files: { "/w/a": "a" } });
  const long = "x".repeat(33000);
  const result = await shell.exec("find a -exec printf '<%s>' '' '" + long + "' '{}' '{}{}' \\;");
  assert.deepEqual([result.exitCode, result.stdout], [0, "<><" + long + "><a><{}{}>"]);
});

test("49 explicit paths return to find without tracing and keep stdin empty", async () => {
  const files = { "/w/run": 'cat; echo "$0:$1"; exit 6' };
  const b = new Bash({ cwd: "/w", files });
  for (const action of ["{} literal \\;", "./run {} +"]) {
    const r = await b.exec("chmod +x run; find ./run -exec " + action + " -print", { stdin: "hidden" });
    const expected = action.endsWith("+") ? "./run\n/w/run:./run\n" : "/w/run:literal\n./run\n";
    assert.deepEqual([r.exitCode, r.stdout, r.stderr], [6, expected, ""]);
  }
});

test("49 at fuel one a failed delete supersedes the child status and preserves bytes", async () => {
  const { shell: b } = probe({ cwd: "/w", files: { "/w/a": new Uint8Array([0, 255, 1]) } });
  const r = await b.exec("find a -exec cat {} \\; -exec rm {} \\; -exec sh -c 'exit 7' \\; -delete");
  assert.equal(r.exitCode, 1);
  assert.deepEqual([...Buffer.from(r.stdout, "latin1")], [0, 255, 1]);
  assert.match(r.stderr, /^find: cannot delete 'a': ENOENT/);
  assert.equal(await b.fs.exists("/w/a"), false);
});
