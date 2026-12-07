// L9b-1 S2: end-to-end JS tests for head and tail (cases 15-34, 53-54, 60).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

const FILES = {
  "/home/user/a.txt": Array.from({ length: 12 }, (_, i) => `l${i + 1}\n`).join(""),
  "/home/user/b.txt": "b1\nb2\nb3",
  "/home/user/e.txt": "",
  "/home/user/nl.txt": "\n\n\n",
  "/home/user/u.txt": "héllo wörld ☃\n",
  "/home/user/d/k.txt": "k\n",
};

test("head end-to-end: line/byte forms, headers, stdin, errors, help", async () => {
  const b = new Bash({ files: FILES, cwd: "/home/user" });
  for (const [script, want, wantErr = "", wantCode = 0] of [
    ["head -n 2 a.txt", "l1\nl2\n"],
    ["head -n2 a.txt", "l1\nl2\n"],
    ["head -2 a.txt", "l1\nl2\n"],
    ["head --lines=2 a.txt", "l1\nl2\n"],
    ["head -0 a.txt", ""],
    ["head -c 4 a.txt", "l1\nl"],
    ["head --bytes=2 u.txt", "hÃ"],
    ["head -q -n 1 a.txt b.txt", "l1\nb1\n"],
    ["head -v -n 1 a.txt", "==> a.txt <==\nl1\n"],
    ["head -n 1 nope.txt a.txt b.txt", "==> a.txt <==\nl1\n\n==> b.txt <==\nb1\n", "head: nope.txt: No such file or directory\n", 1],
    ["printf 'x\\ny\\nz\\n' | head -v -n 2", "x\ny\n"],
    ["head -n abc -c xyz a.txt", "", "head: invalid number of bytes\n", 1],
    ["head -qv a.txt", "", "head: invalid option -- 'qv'\n", 1],
    ["head -- a.txt", "", "head: unrecognized option '--'\n", 1],
  ]) {
    const r = await b.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [want, wantErr, wantCode], script);
  }
  const h = await b.exec("head a.txt --help -x");
  assert.equal(h.exitCode, 0);
  assert.match(h.stdout, /^head - output the first part of files\n/);
});

test("tail end-to-end: line/byte/+N forms, headers, stdin, errors, help", async () => {
  const b = new Bash({ files: FILES, cwd: "/home/user" });
  for (const [script, want, wantErr = "", wantCode = 0] of [
    ["tail -n 2 b.txt", "b2\nb3"],
    ["tail -n2 b.txt", "b2\nb3"],
    ["tail -2 b.txt", "b2\nb3"],
    ["tail --lines=1 nl.txt", "\n"],
    ["tail -n +2 b.txt", "b2\nb3"],
    ["tail -n+11 a.txt", "l11\nl12\n"],
    ["tail -n +0 b.txt", "b1\nb2\nb3"],
    ["tail -n +99 a.txt", ""],
    ["tail +11 a.txt", "==> a.txt <==\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\nl11\nl12\n", "tail: +11: No such file or directory\n", 1],
    ["tail -c 3 b.txt", "\nb3"],
    ["tail --bytes=+3 b.txt", "\nb2\nb3"],
    ["tail -n 1 e.txt b.txt e.txt", "==> e.txt <==\n\n==> b.txt <==\nb3\n==> e.txt <==\n"],
    ["printf 'a\\nb\\nc' | tail -n 2", "b\nc"],
    ["tail -f a.txt", "", "tail: invalid option -- 'f'\n", 1],
    ["tail --follow a.txt", "", "tail: unrecognized option '--follow'\n", 1],
    ["tail -n +x a.txt", "", "tail: invalid number of lines\n", 1],
  ]) {
    const r = await b.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [want, wantErr, wantCode], script);
  }
  const h = await b.exec("tail --help");
  assert.equal(h.exitCode, 0);
  assert.match(h.stdout, /^tail - output the last part of files\n/);
});
