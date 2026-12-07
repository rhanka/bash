// L9b-1 S3: wc cases 35-41 (counts, option forms, totals, unreadable, stdin, chars, errors, help).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

const FILES = {
  "/home/user/a.txt": Array.from({ length: 12 }, (_, i) => `l${i + 1}\n`).join(""),
  "/home/user/b.txt": "b1\nb2\nb3",
  "/home/user/e.txt": "",
  "/home/user/nl.txt": "\n\n\n",
  "/home/user/w.txt": "one two\nthree  four five\n\tsix\r\nseven",
  "/home/user/u.txt": "héllo wörld ☃\n",
  "/home/user/bom.txt": "\ufeffab\n",
  "/home/user/bin.dat": Buffer.from([0x00, 0xff, 0x0a, 0x80, 0xc3, 0xa9, 0x0a]),
  "/home/user/d/k.txt": "k\n",
};

test("wc cases 35-40: counts, option forms, totals, unreadable, stdin, and chars", async () => {
  const b = new Bash({ files: FILES, cwd: "/home/user" });
  for (const [script, out, err = "", code = 0, stdin] of [
    ["wc w.txt", " 3  7 36 w.txt\n"], ["wc -l w.txt", "3 w.txt\n"], ["wc -lw w.txt", "3 7 w.txt\n"],
    ["wc --lines=3 w.txt", "3 w.txt\n"], ["wc w.txt -l", "3 w.txt\n"],
    ['wc -- -l a.txt; echo "[$?]"', " 12  12  39 a.txt\n 12  12  39 total\n[1]\n", "wc: -l: No such file or directory\n"],
    ["wc a.txt b.txt", " 12  12  39 a.txt\n  2   3   8 b.txt\n 14  15  47 total\n"],
    ["wc a.txt nope 2>&1", " 12  12  39 a.txt\n 12  12  39 total\nwc: nope: No such file or directory\n", "", 1],
    ["wc ''", "", "wc: : No such file or directory\n", 1],
    ["printf 'a b\\nc\\n' | wc", "2 3 6\n"], ["echo hi | wc -l - a.txt", "  1 -\n 12 a.txt\n 13 total\n"],
    ["wc -w", "2\n", "", 0, "s1 s2\n"], ["wc", "0 0 0\n", "", 0, ""],
    ["wc -m u.txt", "14 u.txt\n"], ["wc -m bom.txt", "3 bom.txt\n"], ["wc -m bin.dat", "7 bin.dat\n"],
    ["wc -m u.txt bin.dat", " 14 u.txt\n  7 bin.dat\n 21 total\n"],
  ]) {
    const r = await b.exec(script, stdin !== undefined ? { stdin } : {});
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, err, code], script);
  }
});

test("wc case 41: option errors and --help", async () => {
  const b = new Bash({ files: FILES, cwd: "/home/user" });
  for (const [script, err] of [
    ['wc -L w.txt; echo "[$?]"', "wc: invalid option -- 'L'\n"],
    ['wc -lx w.txt; echo "[$?]"', "wc: invalid option -- 'x'\n"],
    ['wc -lé w.txt; echo "[$?]"', "wc: invalid option -- 'é'\n"],
    ['wc --files0-from=x; echo "[$?]"', "wc: unrecognized option '--files0-from=x'\n"],
    ['wc -l nope -x; echo "[$?]"', "wc: invalid option -- 'x'\n"],
  ]) {
    const r = await b.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["[1]\n", err, 0], script);
  }
  const wantHelp = "wc - print newline, word, and byte counts for each file\n\nUsage: wc [OPTION]... [FILE]...\n\nOptions:\n  -c, --bytes      print the byte counts\n  -m, --chars      print the character counts\n  -l, --lines      print the newline counts\n  -w, --words      print the word counts\n      --help       display this help and exit\n";
  for (const s of ["wc --help", "wc w.txt --help", "wc -- --help", "wc -x --help"]) {
    const r = await b.exec(s);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [wantHelp, "", 0], s);
  }
});
