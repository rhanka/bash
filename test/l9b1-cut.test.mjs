// L9b-1 S3: cut cases 42-48 (fields, delimiters, -s, chars, line shapes, list forms, errors, help).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

const FILES = {
  "/home/user/a.txt": Array.from({ length: 12 }, (_, i) => `l${i + 1}\n`).join(""),
  "/home/user/b.txt": "b1\nb2\nb3",
  "/home/user/f.tsv": "a\tb\tc\td\n1\t2\t3\t4\nx\t\tz\t\n",
  "/home/user/t.tsv": "a\tb\tc\td\n1\t2\t3\t4\nnotab\n\nx\t\tz\n",
  "/home/user/g.csv": "a,b,c,d\n1,2,3,4\n,lead\ntrail,\n",
  "/home/user/u2.txt": "héllo\n☃☃x\nab\n",
  "/home/user/bom.txt": "\ufeffab\n",
};

test("cut cases 42-47: fields, delimiters, -s, characters, line shapes, and list forms", async () => {
  const b = new Bash({ files: FILES, cwd: "/home/user" });
  for (const [script, out, stdin] of [
    ["cut -f 2,4 f.tsv", "b\td\n2\t4\n\t\n"], ["cut -f 3- f.tsv", "c\td\n3\t4\nz\t\n"],
    ["cut -f -2 f.tsv", "a\tb\n1\t2\nx\t\n"], ["cut -f 9 f.tsv", "\n\n\n"],
    ["cut -d , -f 2 g.csv", "b\n2\nlead\n\n"], ["cut -d '' -f 2 f.tsv", "b\n2\n\n"],
    ["cut -f 2 f.tsv -d", "b\n2\n\n"], ["cut -d ab -f 1,3", "1ab3\n", "1ab2ab3\n"],
    ["cut -d aa -f 2", "a2\n", "1aaa2\n"], ["cut -s -f 1 t.tsv", "a\n1\nx\n"],
    ["cut --only-delimited -f 2 t.tsv", "b\n2\n\n"], ["cut -ss -f 1 t.tsv", "a\n1\nx\n"],
    ["cut -c 1-2 u2.txt", "hé\n☃☃\nab\n"], ["cut -c 1 bom.txt", "a\n"],
    ["cut -c 1 b.txt", "b\nb\nb\n"], ["cut -f 2", "y\n", "x\ty\n"],
    ["cut -f 1-2-3 f.tsv", "a\tb\n1\t2\nx\t\n"], ["cut -f - f.tsv", "a\tb\tc\td\n1\t2\t3\t4\nx\t\tz\t\n"],
    ["cut -f 0x2 f.tsv", "b\n2\n\n"], ["cut -f 9007199254740991 f.tsv", "\n\n\n"],
    ["cut -f 2- -c 9 a.txt", "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n"],
  ]) {
    const r = await b.exec(script, stdin !== undefined ? { stdin } : {});
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, "", 0], script);
  }
});

test("cut case 48: option errors and --help", async () => {
  const b = new Bash({ files: FILES, cwd: "/home/user" });
  for (const [script, err] of [
    ['cut f.tsv; echo "[$?]"', "cut: you must specify a list of bytes, characters, or fields\n"],
    ['cut -sf 1 f.tsv; echo "[$?]"', "cut: you must specify a list of bytes, characters, or fields\n"],
    ['cut -sx -f 1 f.tsv; echo "[$?]"', "cut: invalid option -- 'sx'\n"],
    ['cut -b 1 a.txt; echo "[$?]"', "cut: invalid option -- 'b'\n"],
    ['cut -- -f 1 f.tsv; echo "[$?]"', "cut: unrecognized option '--'\n"],
    ['cut --complement -f 1 f.tsv; echo "[$?]"', "cut: unrecognized option '--complement'\n"],
    ['cut -f 1 nope -x; echo "[$?]"', "cut: invalid option -- 'x'\n"],
  ]) {
    const r = await b.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["[1]\n", err, 0], script);
  }
  const wantHelp = "cut - remove sections from each line of files\n\nUsage: cut [OPTION]... [FILE]...\n\nOptions:\n  -c LIST              select only these characters\n  -d DELIM             use DELIM instead of TAB for field delimiter\n  -f LIST              select only these fields\n  -s, --only-delimited  do not print lines without delimiters\n      --help           display this help and exit\n";
  for (const s of ["cut --help", "cut -f 1 --help", "cut -x --help"]) {
    const r = await b.exec(s);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [wantHelp, "", 0], s);
  }
});
