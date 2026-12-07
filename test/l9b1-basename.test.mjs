// L9b-1 S1: basename cases 9-13 and 52 (GNU options, suffix, trailing slashes, errors, help).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

test("basename cases 9-12: plain, suffix, multiple, and suffix option", async () => {
  const b = new Bash();
  for (const [script, want] of [
    ["basename /a/b/c.txt", "c.txt\n"], ["basename c.txt", "c.txt\n"], ["basename a/b/", "b\n"],
    ["basename a//", "a\n"], ["basename ./a", "a\n"], ["basename ''", "\n"],
    ["basename 'a b/c d'", "c d\n"], ["basename é/ü.txt", "ü.txt\n"],
    ["basename /a/b/c.txt .txt", "c\n"], ["basename c.txt txt", "c.\n"], ["basename a.tar.gz .gz", "a.tar\n"],
    ["basename a.txt ''", "a.txt\n"], ["basename a.txt .md", "a.txt\n"], ["basename é/ü.txt .txt", "ü\n"],
    ["basename -a a/b c/d e", "b\nd\ne\n"], ["basename --multiple /p/q /r/s", "q\ns\n"],
    ["basename -a x", "x\n"], ["basename -a a '' b", "a\n\nb\n"],
    ["basename -s .txt /a/b.txt c.txt d", "b\nc\nd\n"], ["basename --suffix=.txt x.txt y", "x\ny\n"],
    ["basename -a -s .c a.c b.c", "a\nb\n"], ["basename -s .c -a a.c", "a\n"], ["basename -s '' a.txt", "a.txt\n"],
  ]) {
    const r = await b.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [want, "", 0], script);
  }
});

test("basename cases 13 & 52: help, GNU options, zero, slashes, and errors", async () => {
  const b = new Bash();
  for (const script of ['basename; echo "[$?]"', 'basename -a; echo "[$?]"', 'basename -s .x; echo "[$?]"']) {
    const r = await b.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["[1]\n", "basename: missing operand\n", 0], script);
  }
  const helpOut = (await b.exec("basename --help")).stdout;
  const wantHelp =
    "basename - strip directory and suffix from filenames\n\n" +
    "Usage: basename NAME [SUFFIX]\n" +
    "basename OPTION... NAME...\n\n" +
    "Options:\n" +
    "  -a, --multiple   support multiple arguments\n" +
    "  -s, --suffix=SUFFIX  remove a trailing SUFFIX\n" +
    "      --help       display this help and exit\n";
  assert.equal(helpOut, wantHelp);
  assert.deepEqual([(await b.exec("basename a --help")).stdout, (await b.exec("basename a --help")).exitCode], [helpOut, 0]);

  for (const [script, want] of [
    ["basename /; basename //; basename .txt .txt; basename -s .c .c", "/\n/\n.txt\n.c\n"],
    ["basename -s.txt a.txt; basename --suffix .txt a.txt b.txt; basename -as .txt c.txt d.txt", "a\na\nb\nc\nd\n"],
    ["basename -z a/b; basename -az c d; basename -zs .c e.c f.c", "b\0c\0d\0e\0f\0"],
    ["basename -- -a; basename -; basename -a -- -s x", "-a\n-\n-s\nx\n"],
  ]) {
    const r = await b.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [want, "", 0], script);
  }
  const r5 = await b.exec(
    'basename -x a; echo "[$?]"; basename -é a; echo "[$?]"; basename --bogus a; echo "[$?]"; ' +
    'basename a b c; echo "[$?]"; basename -s; echo "[$?]"; basename --suffix; echo "[$?]"',
  );
  assert.equal(r5.stdout, "[1]\n[1]\n[1]\n[1]\n[1]\n[1]\n");
  assert.equal(r5.stderr,
    "basename: invalid option -- 'x'\nbasename: invalid option -- 'é'\n" +
    "basename: unrecognized option '--bogus'\nbasename: extra operand 'c'\n" +
    "basename: option requires an argument -- 's'\nbasename: option '--suffix' requires an argument\n");
});
