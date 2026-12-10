// L9b S6 direct tests: stat Modify line, snapshot-pinned texts, and the readlink -f limit (section 5.32 row 11).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, INTERNAL } from "./kt.mjs";

const FILES = {
  "/home/user/a.txt": "alpha\n",
  "/home/user/b.txt": "beta\n",
  "/home/user/d/f.txt": "eff\n",
  "/home/user/d/sub/g.txt": "gee\n",
  "/home/user/modefile": { content: "M\n", mode: 384 },
};

function probed(executionLimits) {
  const last = {};
  const hooks = {
    onEngine({ Fiber }) {
      for (const name of ["run", "resume"]) {
        const orig = Fiber.prototype[name];
        Fiber.prototype[name] = function (...args) {
          const r = orig.apply(this, args);
          if (r.tag === "done") Object.assign(last, { status: r.val.status, limit: r.val.limitName });
          return r;
        };
      }
    },
  };
  return { bash: new Bash({ executionLimitProfile: "normal", executionLimits, cwd: "/home/user", files: FILES, [INTERNAL]: hooks }), last };
}

test("snapshot-pinned texts: mv same file, ln access, cp missing operand", async () => {
  const bash = new Bash({ cwd: "/home/user", files: FILES });
  const runs = [
    ["mv a.txt a.txt", "", "", 0],
    ["ln missing.txt newhard", "", "ln: failed to access 'missing.txt': No such file or directory\n", 1],
    ["cp", "", "cp: missing destination file operand\n", 1],
    ["cp a.txt", "", "cp: missing destination file operand\n", 1],
    ["mv", "", "mv: missing destination file operand\n", 1],
  ];
  for (const [script, out, err, code] of runs) {
    const r = await bash.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, err, code], script);
  }
});


