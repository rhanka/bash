// Direct Group D assertions for P-L9b-9 (tee): the oracle cases 11-12 record
// the reference behaviour; the kernel implements the proposed GNU row.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

async function run(files, script) {
  const bash = new Bash({ files, cwd: "/home/user" });
  const result = await bash.exec(script);
  return { bash, result };
}

test("P-L9b-9: tee - is a second stdout and creates no file named -", async () => {
  const { bash, result } = await run({}, "printf 'V\\n' | tee -; echo \"[$?]\"");
  assert.equal(result.stdout, "V\nV\n[0]\n");
  assert.equal(result.stderr, "");
  assert.equal(await bash.fs.exists("/home/user/-"), false);
});

test("P-L9b-9: tee write failures are diagnosed with status 1, stdout continues", async () => {
  const { bash, result } = await run({ "/home/user/d/k.txt": "k\n" },
    "printf 'hi\\n' | tee no/dir/f.txt; echo \"[$?]\"");
  assert.equal(result.stdout, "hi\n[1]\n");
  assert.equal(result.stderr, "tee: cannot write 'no/dir/f.txt': No such file or directory\n");
  assert.equal(await bash.fs.exists("/home/user/no/dir/f.txt"), false);
});

test("P-L9b-9: tee on a directory reports Is a directory and leaves it intact", async () => {
  const { bash, result } = await run({ "/home/user/d/k.txt": "k\n" },
    "printf 'hi\\n' | tee d; echo \"[$?]\"");
  assert.equal(result.stdout, "hi\n[1]\n");
  assert.equal(result.stderr, "tee: cannot write 'd': Is a directory\n");
  assert.equal(await bash.fs.readFile("/home/user/d/k.txt"), "k\n");
});

test("P-L9b-9: one bad file does not stop a good file", async () => {
  const { bash, result } = await run({}, "printf 'hi\\n' | tee no/dir/f.txt good.txt; echo \"[$?]\"");
  assert.equal(result.stdout, "hi\n[1]\n");
  assert.equal(result.stderr, "tee: cannot write 'no/dir/f.txt': No such file or directory\n");
  assert.equal(await bash.fs.readFile("/home/user/good.txt"), "hi\n");
});

test("tee -a on a bad path diagnoses the same way and creates nothing", async () => {
  const { bash, result } = await run({}, "printf 'hi\\n' | tee -a no/dir/f.txt; echo \"[$?]\"");
  assert.equal(result.stdout, "hi\n[1]\n");
  assert.equal(result.stderr, "tee: cannot write 'no/dir/f.txt': No such file or directory\n");
  assert.equal(await bash.fs.exists("/home/user/no/dir/f.txt"), false);
  assert.equal(await bash.fs.exists("/home/user/no"), false);
});
