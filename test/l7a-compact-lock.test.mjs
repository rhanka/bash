// L7a spec 5.6.3: `bash.compact()` runs under the volume lock. It waits for the in-flight execs of every shell
// on the store, and execs started while it is pending queue behind it, so no write lands on a detached store.
import { test } from "node:test";
import assert from "node:assert/strict";
import { InMemoryFs, INTERNAL, bash, internal } from "./kt.mjs";

/** A custom command `w` that waits until `release()` is called. */
function gated() {
  let release;
  const gate = new Promise((resolve) => { release = resolve; });
  const command = { name: "w", execute: async () => { await gate; return { stdout: "", stderr: "", exitCode: 0 }; } };
  return { command, release: () => release() };
}

for (const journal of [false, true]) {
  test(`compact waits for an in-flight exec and queues new ones (journal: ${journal})`, async () => {
    const { command, release } = gated();
    const b = bash({ journal, customCommands: [command] });
    await b.fs.writeFile("/\u0001journal-stage", "guest");
    const p = b.exec("w; __vfs write /after 2; echo rc=$?");
    await new Promise((resolve) => setTimeout(resolve, 0));
    const c = b.compact();
    const q = b.exec("__vfs exists /after");
    let done = false;
    c.then(() => { done = true; });
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.equal(done, false, "compaction waits for the gated exec");
    release();
    assert.equal((await p).stdout, "rc=0\n");
    await c;
    assert.equal((await q).stdout, "1\n", "the queued exec runs after the compaction");
    assert.equal((await b.exec("__vfs exists /after")).stdout, "1\n");
    assert.equal(await b.readFile("/\u0001journal-stage"), "guest");
  });
}

test("compact waits for the in-flight execs of every shell on a shared store", async () => {
  const { command, release } = gated();
  const fs = new InMemoryFs({}, { [INTERNAL]: { hooks: internal() } });
  const a = bash({ fs, isolation: "shared", customCommands: [command] });
  const b = bash({ fs, isolation: "shared" });
  assert.equal((await b.exec("echo ready")).exitCode, 0);
  const p = a.exec("w; __vfs write /from-a 1; echo rc=$?");
  await new Promise((resolve) => setTimeout(resolve, 0));
  const c = b.compact();
  await new Promise((resolve) => setTimeout(resolve, 0));
  release();
  assert.equal((await p).stdout, "rc=0\n");
  await c;
  assert.equal((await a.exec("__vfs exists /from-a")).stdout, "1\n");
  assert.equal((await b.exec("__vfs exists /from-a")).stdout, "1\n");
});
