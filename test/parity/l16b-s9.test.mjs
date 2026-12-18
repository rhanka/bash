// Replay all slices through the published Node entry, including the VFS diff.
import assert from "node:assert/strict";
import { once } from "node:events";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { runParity } from "../../harness/parity/replay.mjs";
import { startFixture } from "../fixtures/l16b/loopback.mjs";

const adapter = {
  async create({ files, env, engine }) {
    const shell = new Bash({ ...engine, env, files: Object.keys(files).length ? files : undefined });
    return {
      exec({ script, ...options }) { return shell.exec(script, options); },
      async readFs() {
        const entries = new Map();
        for (const path of shell.fs.getAllPaths()) {
          const { mode, isFile, isDirectory } = await shell.fs.lstat(path);
          if (isFile) entries.set(path, { kind: "file", mode, content: await shell.fs.readFileBuffer(path) });
          else if (isDirectory) entries.set(path, { kind: "directory", mode });
          else entries.set(path, { kind: "symlink", target: await shell.fs.readlink(path) });
        }
        return entries;
      },
      dispose() {},
    };
  },
};

test("curl through the Node package", async t => {
  const server = await startFixture();
  try {
    let total = 0;
    for (let i = 1; i <= 9; i++) {
      const casesDir = fileURLToPath(new URL(`../cases/l16b-s${i}`, import.meta.url));
      const { outcomes, invalid } = await runParity({ adapter, casesDir, snapshotsDir: casesDir });
      assert.deepEqual(invalid, []);
      for (const row of outcomes) {
        await t.test(row.id, () => assert.equal(row.status, "passed", row.message));
        total++;
      }
    }
    assert.equal(total, 16);
  } finally {
    server.close();
    await once(server, "close");
  }
});
