import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, test } from "node:test";
import { Bash, INTERNAL } from "./kt.mjs";

function shell(options, onYield) {
  const state = { yields: 0 };
  state.sh = new Bash({ cwd: "/", ...options, [INTERNAL]: { onEngine({ Fiber }) {
    const run = Fiber.prototype.run;
    Fiber.prototype.run = function () {
      const step = run.call(this, 1n);
      if (step.tag === "out-of-fuel") { state.yields++; onYield?.(state.yields); }
      if (step.tag === "done") state.limit = step.val.limitName;
      return step;
    };
  } } });
  return state;
}

describe("yq command limits", () => {
  const aliases = "a: &a [1, 2]\nb: &b [*a, *a]\nc: [*b, *b]";
  for (const [name, cap, source, filter] of [
    ["maxQueryElements", 25, aliases, ".a"],
    ["maxQueryDepth", 4, aliases, ".a"],
    ["maxArrayElements", 8, "[1,2,3,4,5,6,7,8]", "."],
    ["maxInputBytes", 4, "x: 1", "."],
    ["maxOutputSize", 8, "[abc, def]", ".[]"],
  ]) {
    test("yq preserves the typed " + name + " limit and the original file", async () => {
      for (const over of [0, 1]) {
        const state = shell({ files: { "/f": source }, executionLimits: { [name]: cap - over } });
        const r = await state.sh.exec("yq -i '" + filter + "' f");
        assert.deepEqual([r.exitCode, r.stdout], [over ? 126 : 0, ""], r.stderr);
        if (over) {
          assert.equal(state.limit, name);
          assert.equal(await state.sh.fs.readFile("/f"), source);
        } else assert.notEqual(await state.sh.fs.readFile("/f"), source);
      }
    });
  }

  test("aliases charge logical expansion, including cycles", async () => {
    let source = "a: &a []";
    let prev = "a";
    for (const key of "bcdefghijklmnopqrstuvw") {
      source += "\n" + key + ": &" + key + " [*" + prev + ", *" + prev + "]";
      prev = key;
    }
    for (const stdin of ["&a [*a]", source]) {
      const state = shell({ executionLimits: { maxQueryElements: 1000 } });
      const r = await state.sh.exec("yq -o json .", { stdin });
      assert.deepEqual([r.exitCode, r.stdout, state.limit], [126, "", "maxQueryElements"]);
    }
  });

  test("deep YAML and late output failures publish no partial results", async () => {
    const state = shell({ executionLimits: { maxQueryDepth: 16, maxOutputSize: 8192 } });
    const deep = await state.sh.exec("yq .", { stdin: "- ".repeat(1024) + "x" });
    assert.deepEqual([deep.exitCode, state.limit], [126, "maxQueryDepth"]);
    const large = await state.sh.exec("yq -o json -r '.[]'", { stdin: "[ok," + "x".repeat(9000) + "]" });
    assert.deepEqual([large.exitCode, large.stdout, state.limit], [126, "", "maxOutputSize"]);
  });

  test("one-tick lazy input and joined output resume exactly once", async () => {
    let reads = 0;
    const text = "é".repeat(9000);
    const state = shell({ files: { "/f.json": async () => {
      reads++;
      return JSON.stringify([text, "end"]);
    } } });
    const r = await state.sh.exec("yq -o json -rj '.[]' f.json");
    assert.deepEqual([r.exitCode, r.stdout, reads], [0, text + "end", 1]);
    assert.ok(state.yields > 10);
  });

  test("help wins over invalid flags and resumes without repeating text", async () => {
    const snap = new URL("./cases/l15b1-s1/01-formats.snap.json", import.meta.url);
    const expected = JSON.parse(readFileSync(snap)).steps[0].stdout;
    const state = shell();
    const r = await state.sh.exec("yq -x " + "x ".repeat(80) + "--help");
    assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, expected, ""]);
    assert.ok(state.yields > 0);
  });

  test("slurp distinguishes an empty YAML stream, a single JSON root and null input", async () => {
    const { sh } = shell();
    for (const [args, stdin, expected] of [
      ["", "", "[]"], ["-p json", "", "[null]"], ["-p json", "[1,2]", "[[1,2]]"],
      ["-n", "ignored", "null"], ["", "---\n---\n", "[null,null]"],
    ]) {
      const r = await sh.exec("yq -s -o json -c " + args + " .", { stdin });
      assert.deepEqual([r.exitCode, r.stdout], [0, expected + "\n"], r.stderr);
    }
    const fail = await sh.exec("yq -s -p json .", { stdin: "1\n2" });
    assert.equal(fail.exitCode, 5);
    assert.match(fail.stderr, /after JSON at position 2 \(line 2 column 1\)/);
  });

  test("yq resolves env and $ENV from the sandbox shell", async () => {
    const { sh } = shell();
    const setup = "export D3_VALUE=42; D3_LOCAL=local; ";
    for (const [args, filter, stdin, expected] of [
      ["-n", "[env.D3_VALUE, env.D3_MISSING, env.D3_LOCAL]", "", '["42",null,"local"]\n'],
      ["-n", "def from_env: $ENV.D3_VALUE; from_env", "", '"42"\n'],
      ["-s", ".[] | [., $ENV.D3_VALUE]", "---\n1\n---\n2\n", '[1,"42"]\n[2,"42"]\n'],
    ]) {
      const r = await sh.exec(setup + `yq ${args} -o json -c '${filter}'`, { stdin });
      assert.deepEqual([r.exitCode, r.stdout], [0, expected], r.stderr);
    }
  });

  test("slurped JSON and filter parsing propagate typed limits before editing", async () => {
    for (const [limit, cap, script] of [
      ["maxQueryElements", 1, "yq -i -s . f.json"],
      ["maxQueryTokens", 2, "yq -i '.x' f.json"],
      ["maxQueryDepth", 5, "yq -i '((((((.))))))' f.json"],
    ]) {
      const src = '{"x":1}';
      const state = shell({ files: { "/f.json": src }, executionLimits: { [limit]: cap } });
      const r = await state.sh.exec(script);
      assert.deepEqual([r.exitCode, state.limit, r.stdout], [126, limit, ""], r.stderr);
      assert.equal(await state.sh.fs.readFile("/f.json"), src);
    }
  });

  test("binary JSON rejects a literal NUL and preserves an escaped NUL", async () => {
    const { sh } = shell();
    const exec = stdin => sh.exec("yq -p json -o json -c .", { stdin, stdinKind: "bytes" });
    const bad = await exec('"a\0b"');
    assert.deepEqual([bad.exitCode, bad.stdout], [5, ""]);
    assert.match(bad.stderr, /Bad control character in string literal in JSON at position 2/);
    const ok = await exec('"a\\u0000b"');
    assert.deepEqual([ok.exitCode, ok.stdout], [0, '"a\\u0000b"\n']);
  });

  test("a late query failure drops already rendered values and leaves the file intact", async () => {
    const { sh } = shell({ files: { "/f": "v: 2" } });
    for (const args of ["", "-i"]) {
      const r = await sh.exec("yq " + args + " '.v, error(\"late\")' f");
      assert.deepEqual([r.exitCode, r.stdout], [5, ""], r.stderr);
      assert.match(r.stderr, /late/);
      assert.equal(await sh.fs.readFile("/f"), "v: 2");
    }
  });

  test("cancelling a staged edit leaves the old contents intact", async () => {
    const ac = new AbortController();
    const source = "x: " + "q".repeat(65536);
    const state = shell({ files: { "/f": source } }, n => { if (n === 30) ac.abort(); });
    const r = await state.sh.exec("yq -i '.x = 2' f", { signal: ac.signal });
    assert.deepEqual([r.exitCode, r.stdout], [124, ""]);
    assert.equal(await state.sh.fs.readFile("/f"), source);
    assert.equal((await state.sh.exec("yq -n .")).stdout, "null\n");
  });
});
