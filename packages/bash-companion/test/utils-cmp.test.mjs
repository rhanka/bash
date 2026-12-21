import { test } from "node:test";
import assert from "node:assert/strict";
import { makeBash } from "./helpers.mjs";
const FILES = {
  "a.txt": "hello\nworld\n", "b.txt": "hello\nworld\n", "c.txt": "hello\nWorld\n",
  "short.txt": "hel", "long.txt": "hello\nworld\nEXTRA", e1: "", e2: "",
  m1: "x\ny\nz\nQ\n", m2: "x\ny\nz\nR\n", p1: "aaBBcc", p2: "aaXXcc",
  L1: "ab\ncd\nef", L2: "ab\ncd",
  bin1: new Uint8Array([0, 1, 2]), bin2: new Uint8Array([0, 1, 3]),
  h1: new Uint8Array([0xff]), h2: new Uint8Array([0x00]),
};
const TRY = "cmp: Try 'cmp --help' for more information.\n";
async function cmpBash() {
  const b = makeBash({ files: FILES });
  await b.fs.mkdir("/home/user/adir").catch(() => {});
  await b.fs.symlink("loop2", "/home/user/loop1");
  await b.fs.symlink("loop1", "/home/user/loop2");
  return b;
}
const CASES = [
  ["cmp a.txt b.txt", 0, "", ""], ["cmp e1 e2", 0, "", ""],
  ["cmp a.txt c.txt", 1, "a.txt c.txt differ: char 7, line 2\n", ""],
  ["cmp bin1 bin2", 1, "bin1 bin2 differ: char 3, line 1\n", ""],
  ["cmp e1 a.txt", 1, "", "cmp: EOF on 'e1' which is empty\n"],
  ["cmp a.txt e1", 1, "", "cmp: EOF on 'e1' which is empty\n"],
  ["cmp a.txt short.txt", 1, "", "cmp: EOF on 'short.txt' after byte 3, in line 1\n"],
  ["cmp short.txt a.txt", 1, "", "cmp: EOF on 'short.txt' after byte 3, in line 1\n"],
  ["cmp a.txt long.txt", 1, "", "cmp: EOF on 'a.txt' after byte 12, line 2\n"],
  ["cmp -i 3 L1 L2", 1, "", "cmp: EOF on 'L2' after byte 2, in line 1\n"],
  ["cmp -l a.txt c.txt", 1, " 7 167 127\n", ""], ["cmp -l m1 m2", 1, "7 121 122\n", ""],
  ["cmp -l p1 p2", 1, "3 102 130\n4 102 130\n", ""], ["cmp -l bin1 bin2", 1, "3   2   3\n", ""],
  ["cmp -l a.txt short.txt", 1, "", "cmp: EOF on 'short.txt' after byte 3\n"],
  ["cmp -l p1 p2 2", 1, "1 102 141\n2 102 141\n3 143 130\n4 143 130\n", "cmp: EOF on 'p1' after byte 4\n"],
  ["cmp -l p1 p2 0 2", 1, "1 141 130\n2 141 130\n3 102 143\n4 102 143\n", "cmp: EOF on 'p2' after byte 4\n"],
  ["cmp -i 2 -l p1 p2", 1, "1 102 130\n2 102 130\n", ""],
  ["cmp -b a.txt c.txt", 1, "a.txt c.txt differ: byte 7, line 2 is 167 w 127 W\n", ""],
  ["cmp -b -l a.txt c.txt", 1, " 7 167 w    127 W\n", ""],
  ["cmp -b -l p1 p2", 1, "3 102 B    130 X\n4 102 B    130 X\n", ""],
  ["cmp -b h1 h2", 1, "h1 h2 differ: byte 1, line 1 is 377 M-^?   0 ^@\n", ""],
  ["cmp -b -l h1 h2", 1, "1 377 M-^?   0 ^@\n", ""],
  ["cmp -b bin1 bin2", 1, "bin1 bin2 differ: byte 3, line 1 is   2 ^B   3 ^C\n", ""],
  ["cmp -b -l bin1 bin2", 1, "3   2 ^B     3 ^C\n", ""],
  ["cmp -s a.txt c.txt", 1, "", ""], ["cmp -s a.txt b.txt", 0, "", ""],
  ["cmp -s a.txt nope", 2, "", ""], ["cmp -s a.txt adir", 2, "", "cmp: adir: Is a directory\n"],
  ["cmp -s loop1 a.txt", 2, "", ""], ["cmp -s '' a.txt", 2, "", ""],
  ["cmp -i 2 p1 p2", 1, "p1 p2 differ: char 1, line 1\n", ""],
  ["cmp -i 2:0 p1 p2", 1, "p1 p2 differ: char 1, line 1\n", ""],
  ["cmp -i 0:2 p1 p2", 1, "p1 p2 differ: char 1, line 1\n", ""],
  ["cmp p1 p2 2", 1, "p1 p2 differ: char 1, line 1\n", ""],
  ["cmp p1 p2 2 2", 1, "p1 p2 differ: char 1, line 1\n", ""],
  ["cmp p1 p2 0 2", 1, "p1 p2 differ: char 1, line 1\n", ""],
  ["cmp -i 4 m1 m2", 1, "m1 m2 differ: char 3, line 2\n", ""],
  ["cmp -i 2 m1 m2", 1, "m1 m2 differ: char 5, line 3\n", ""],
  ["cmp -i 1K a.txt c.txt", 0, "", ""], ["cmp -i 1k a.txt c.txt", 0, "", ""],
  ["cmp -n 1k a.txt c.txt", 1, "a.txt c.txt differ: char 7, line 2\n", ""],
  ["cmp -n 5 a.txt c.txt", 0, "", ""], ["cmp -n 0 a.txt c.txt", 0, "", ""],
  ["cmp -n 100 a.txt c.txt", 1, "a.txt c.txt differ: char 7, line 2\n", ""],
  ["cmp -l -n 2 a.txt c.txt", 0, "", ""], ["cmp -i 2 -n 2 p1 p2", 1, "p1 p2 differ: char 1, line 1\n", ""],
  ["cmp -i 6 a.txt c.txt", 1, "a.txt c.txt differ: char 1, line 1\n", ""],
  ["cmp a.txt nope", 2, "", "cmp: nope: No such file or directory\n"],
  ["cmp nope1 nope2", 2, "", "cmp: nope1: No such file or directory\n"],
  ["cmp a.txt adir", 2, "", "cmp: adir: Is a directory\n"],
  ["cmp loop1 a.txt", 2, "", "cmp: loop1: Too many levels of symbolic links\n"],
  ["cmp '' a.txt", 2, "", "cmp: '': No such file or directory\n"],
  ["cmp a.txt ''", 2, "", "cmp: '': No such file or directory\n"],
  ["cmp", 2, "", "cmp: missing operand after 'cmp'\n" + TRY],
  ["cmp -z a.txt b.txt", 2, "", "cmp: invalid option -- 'z'\n" + TRY],
  ["cmp -i x a.txt b.txt", 2, "", "cmp: invalid --ignore-initial value 'x'\n" + TRY],
  ["cmp -n x a.txt b.txt", 2, "", "cmp: invalid --bytes value 'x'\n" + TRY],
  ["cmp -i : a.txt b.txt", 2, "", "cmp: invalid --ignore-initial value ':'\n" + TRY],
  ["cmp -i 2: a.txt b.txt", 2, "", "cmp: invalid --ignore-initial value ''\n" + TRY],
  ["cmp -i 1:x a.txt b.txt", 2, "", "cmp: invalid --ignore-initial value 'x'\n" + TRY],
  ["cmp -i x:1 a.txt b.txt", 2, "", "cmp: invalid --ignore-initial value 'x:1'\n" + TRY],
  ["cmp -i 1:2:3 a.txt b.txt", 2, "", "cmp: invalid --ignore-initial value '2:3'\n" + TRY],
  ["cmp a.txt b.txt 1 2 3", 2, "", "cmp: extra operand '3'\n" + TRY],
  ["cmp -s -l a.txt b.txt", 2, "", "cmp: options -l and -s are incompatible\n" + TRY],
  ["cmp --bad", 2, "", "cmp: unrecognized option '--bad'\n" + TRY],
  ["cmp a.txt c.txt x", 2, "", "cmp: invalid --ignore-initial value 'x'\n" + TRY],
];
test("cmp matches GNU exit codes, differ lines, -l/-b rows, EOF and errors", async () => {
  const b = await cmpBash();
  for (const [cmd, rc, out, err] of CASES) {
    assert.deepEqual(await b.exec(cmd).then((r) => [r.exitCode, r.stdout, r.stderr]), [rc, out, err], cmd);
  }
  for (const [cmd, stdin, rc, out, err] of [
    ["cmp a.txt -", "hello\nworld\n", 0, "", ""],
    ["cmp a.txt -", "hello\nWorld\n", 1, "a.txt - differ: char 7, line 2\n", ""],
    ["cmp - c.txt", "hello\nworld\n", 1, "- c.txt differ: char 7, line 2\n", ""],
    ["cmp a.txt", "hello\nworld\n", 0, "", ""],
    ["cmp a.txt", "", 1, "", "cmp: EOF on '-' which is empty\n"],
  ]) {
    assert.deepEqual(await b.exec(cmd, { stdin }).then((r) => [r.exitCode, r.stdout, r.stderr]), [rc, out, err], cmd);
  }
  assert.equal((await b.exec("cmp --help")).exitCode, 0);
  assert.match((await b.exec("cmp --version")).stdout, /^cmp /);
});
