import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, InMemoryFs } from "../host/index.js";

function mount(ram, beforeWrite = () => {}) {
  return {
    stat: ram.stat.bind(ram),
    readFileBuffer: ram.readFileBuffer.bind(ram),
    appendFile: ram.appendFile.bind(ram),
    async writeFile(path, bytes) {
      await beforeWrite(path);
      await ram.writeFile(path, bytes);
    },
  };
}

test("mounted scratch redirection resumes opening and writing across fuel slices", async () => {
  const input = "x".repeat(8192) + "café";
  const ram = new InMemoryFs({ "/input/source": input, "/scratch/note": "old" });
  const fs = mount(ram, () => new Promise((resolve) => setImmediate(resolve)));
  let pauses = 0;
  const bash = new Bash({ cwd: "/input", fs,
    [Symbol.for("@sentropic/bash.internal")]: { onEngine(engine) {
      const resume = engine.Fiber.prototype.resume;
      engine.Fiber.prototype.resume = function (...args) {
        const step = resume.apply(this, args);
        if (step.tag === "out-of-fuel") pauses++;
        return step;
      };
      const run = engine.Fiber.prototype.run;
      engine.Fiber.prototype.run = function () {
        const step = run.call(this, 1n);
        if (step.tag === "out-of-fuel") pauses++;
        return step;
      };
    } },
  });
  const result = await bash.exec("cat source > /scratch/note; cat /scratch/note", { rawScript: true });
  assert.deepEqual([result.stdout, result.stderr, result.exitCode], [input, "", 0]);
  assert.equal(await ram.readFile("/scratch/note"), input);
  assert.ok(pauses > 2);
});
