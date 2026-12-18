import assert from "node:assert/strict";
import { existsSync } from "node:fs";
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

const registered = existsSync(new URL("../kernel/src/cmd/yq.rs", import.meta.url));
describe("yq command limits", { skip: registered ? false : "pending Y7 registration" }, () => {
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
