import assert from "node:assert/strict";
import { test } from "node:test";
import { gzipSync } from "node:zlib";
import { Bash } from "../host/index.js";
import { INTERNAL } from "./kt.mjs";

const tiny = {
  onEngine({ Fiber }) {
    const run = Fiber.prototype.run;
    Fiber.prototype.run = function () { return run.call(this, 1n); };
  },
};

test("rg resumes pattern and source reads, then decodes before testing for NUL", async () => {
  const seen = [];
  const lazy = (name, bytes) => async () => { seen.push(name); return bytes; };
  const text = "x".repeat(9000) + "Foo\ntail";
  const shell = new Bash({ cwd: "/src", [INTERNAL]: tiny, files: {
    "/src/pat": lazy("pat", "foo\ntail\n"),
    "/src/data": lazy("data", gzipSync(text)),
    "/src/nul": lazy("nul", gzipSync(text + "\0")),
  } });
  const list = await shell.exec("rg --files");
  assert.deepEqual([list.stdout, seen], ["data\nnul\npat\n", []]);
  const r = await shell.exec("rg -z -f pat -o data nul");
  assert.deepEqual([r.exitCode, r.stderr, r.stdout], [0, "", "data:1:Foo\ndata:2:tail\n"]);
  assert.deepEqual(seen, ["pat", "data", "nul"]);
  assert.equal((await shell.exec("rg -zuuu -o foo nul")).stdout, "Foo\n");
});

test("rg archive caps include the exact boundary and accumulate across files", async () => {
  const zip = gzipSync("foo\n");
  for (const [key, limit] of [
    ["maxArchiveEntryBytes", 4], ["maxArchiveBytes", 8],
    ["maxArchiveEntries", 2], ["maxArchiveCompressedBytes", zip.length * 2],
  ]) {
    for (const delta of [0, -1]) {
      const shell = new Bash({ cwd: "/", files: { "/a": zip, "/b": zip },
        executionLimits: { [key]: limit + delta } });
      const r = await shell.exec("rg -z foo a b");
      assert.deepEqual([r.exitCode, r.stdout], delta ? [126, ""] : [0, "a:1:foo\nb:1:foo\n"], key + r.stderr);
    }
  }
});

test("rg counts pattern input and caps staged replacements and match density", async () => {
  for (const [key, limit] of [["maxInputBytes", 14], ["maxArrayElements", 6], ["maxOutputSize", 19]]) {
    const run = value => new Bash({ cwd: "/", files: { "/p": "a\n", "/f": "a".repeat(6) + "b".repeat(6) },
      executionLimits: { [key]: value } }).exec("rg -f p -r xx f");
    const r = await run(limit);
    assert.deepEqual([r.exitCode, r.stdout], [0, "x".repeat(12) + "bbbbbb\n"], key + r.stderr);
    assert.equal((await run(limit - 1)).exitCode, 126, key);
  }
});

test("rg cancellation while awaiting the second file discards buffered output", async () => {
  const ac = new AbortController();
  const shell = new Bash({ cwd: "/", files: {
    "/a": "foo\n", "/b": async () => { ac.abort(); return "foo\n"; },
  } });
  const r = await shell.exec("rg foo a b", { signal: ac.signal });
  assert.deepEqual([r.exitCode, r.stdout], [124, ""]);
  assert.equal((await shell.exec("rg foo a")).stdout, "foo\n");
});

test("rg emits complete JSON under tiny fuel and a summary even without hits", async () => {
  const shell = new Bash({ cwd: "/", [INTERNAL]: tiny, files: {
    "/a": "🍇\nfoo foo\n", "/b": "nil\n",
  } });
  for (const pattern of ["foo", "none"]) {
    const hit = pattern === "foo";
    const r = await shell.exec("rg --json " + pattern + " a b");
    assert.equal(r.exitCode, hit ? 0 : 1, r.stderr);
    const events = r.stdout.trimEnd().split("\n").map(line => JSON.parse(line));
    assert.deepEqual(events.map(e => e.type), hit ? ["begin", "match", "end", "summary"] : ["summary"]);
    if (hit) {
      const { lines, absolute_offset, submatches } = events[1].data;
      assert.deepEqual([lines.text, absolute_offset, submatches.map(s => [s.start, s.end])],
        ["foo foo\n", 3, [[0, 3], [4, 7]]]);
      assert.equal(events[2].data.binary_offset, null);
    }
    const { stats, elapsed_total } = events.at(-1).data;
    assert.deepEqual([stats.searches, stats.searches_with_match, stats.matches, stats.bytes_searched],
      [2, Number(hit), Number(hit), 15]);
    for (const time of [elapsed_total, ...events.filter(e => e.data.stats).map(e => e.data.stats.elapsed)]) {
      for (const n of [time.secs, time.nanos]) assert.ok(Number.isFinite(n) && n >= 0);
    }
  }
});

test("rg multiline projections, context gaps and per-file limits survive yields", async () => {
  const shell = new Bash({ cwd: "/", [INTERNAL]: tiny, files: {
    "/a": "foo\nx\ny\nz\nfoo", "/b": "foo\nfoo\n",
  } });
  for (const [script, expected] of [
    ["rg -U -o 'foo\\nx' a", "foo\nx\n"],
    ["rg -C1 --context-separator SEP foo a", "foo\nx\nSEP\nz\nfoo\n"],
    ["rg -m1 foo a b", "a:1:foo\nb:1:foo\n"],
    ["rg -r '<$1>' 'f(oo)' b", "<oo>\n<oo>\n"],
  ]) {
    const r = await shell.exec(script);
    assert.deepEqual([r.exitCode, r.stdout], [0, expected], script + r.stderr);
  }
});

test("rg separates stdin patterns from stdin searches and reports failed pattern reads", async () => {
  const shell = new Bash({ cwd: "/", files: { "/f": "foo food\nfoo\n" }, [INTERNAL]: tiny });
  for (const [script, expected] of [
    ["rg -f - f", "foo food\nfoo\n"],
    ["rg -l foo", "(standard input)\n"],
    ["rg --json foo", "1:foo\n"],
    ["rg -or '<$0:$1>' 'f(o+)' f", "<foo:oo>\n<foo:oo>\n<foo:oo>\n"],
    ["rg -U -r '<$1>' 'f(o+)' f", "<oo> <oo>d\n<oo>\n"],
  ]) {
    const r = await shell.exec(script, { stdin: "foo\n" });
    assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, expected, ""], script);
  }
  const r = await shell.exec("rg -f missing f");
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [2, "", "rg: missing: No such file or directory\n"]);
});
