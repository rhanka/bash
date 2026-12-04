import assert from "node:assert/strict";
import manifest from "../../package.json" with { type: "json" };
import { Bash } from "../../host/index.js";

export default {
  name: manifest.name,
  version: manifest.version,

  async create({ files, cwd, profile, engine: { la1, rejectSteps = [], abortOnEntry, maxOutput } }) {
    assert.equal(la1, true);
    assert.equal(cwd, "/input");
    let calls = 0;
    let aborts = 0;
    let controller;
    let index = 0;
    const bash = Bash.forAgent({
      files,
      executionLimitProfile: profile,
      executionLimits: maxOutput === undefined ? undefined : { maxOutputSize: maxOutput },
      async read({ key }, { signal, maxBytes }) {
        calls++;
        assert.equal(maxBytes, 256);
        if (key === "topic") return "café";
        if (key === "large") return "x".repeat(257);
        if (key !== "wait") return null;
        assert.ok(controller);
        return new Promise((resolve) => {
          signal.addEventListener("abort", () => { aborts++; resolve("late"); }, { once: true });
          queueMicrotask(() => controller.abort());
        });
      },
    });
    await bash.fs.stat("/scratch");

    return {
      async exec({ script, ...options }) {
        const reject = rejectSteps.includes(++index);
        if (abortOnEntry) {
          controller = new AbortController();
          options.signal = controller.signal;
        }
        const before = calls;
        let result;
        let rejected = false;
        try {
          result = await bash.exec(script, options);
        } catch (error) {
          if (!reject) throw error;
          assert.equal(error.constructor, Error);
          assert.equal(error.code, undefined);
          const { name, message } = error;
          result = { stdout: JSON.stringify({ name, message }), stderr: "", exitCode: 0, env: {} };
          rejected = true;
        }
        if (reject) {
          assert.ok(rejected, `step ${index} was expected to reject`);
          assert.equal(calls - before, 0);
        }
        if (abortOnEntry) assert.deepEqual([calls - before, aborts], [1, 1]);
        return result;
      },

      async readFs() {
        const entries = new Map();
        for (const path of bash.fs.getAllPaths()) {
          const { isDirectory, isFile, mode } = await bash.fs.lstat(path);
          if (isDirectory) entries.set(path, { kind: "directory", mode });
          else {
            assert.ok(isFile);
            entries.set(path, { kind: "file", mode, content: await bash.fs.readFileBuffer(path) });
          }
        }
        return entries;
      },
      dispose() {},
    };
  },
};
