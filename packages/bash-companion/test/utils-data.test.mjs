import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { makeBash } from "./helpers.mjs";

const FILES = {
  "in.txt": "hello\nworld\n",
  "alphabet.txt": "abcdefghijklmnopqrstuvwxyz0123456789",
  "five.txt": "abcde",
  "upper.txt": "HELLO\nWORLD\n",
  bin: new Uint8Array([0, 1, 2, 0xff, 0x41, 0x5a, 0x61, 0x7a]),
};

const dataBash = () => makeBash({ files: FILES });
const host = (cmd, args, input) => execFileSync(cmd, args, {
  input, encoding: "latin1", stdio: ["pipe", "pipe", "ignore"], env: { ...process.env, LC_ALL: "C" },
});

// --- dd ---

test("dd copies with bs/count/skip and matches host stdout", async () => {
  const b = dataBash();
  let r = await b.exec("dd if=in.txt of=out.txt bs=3 status=none");
  assert.deepEqual([r.exitCode, r.stderr, (await b.exec("cat out.txt")).stdout], [0, "", "hello\nworld\n"]);
  for (const [args, input] of [
    ["bs=1 skip=5 count=4 status=none", FILES["alphabet.txt"]],
    ["bs=4 count=2 status=none", FILES["alphabet.txt"]],
    ["bs=1 skip=30 status=none", FILES["alphabet.txt"]],
    ["bs=1 skip=99 status=none", FILES["alphabet.txt"]],
    ["count=0 status=none", FILES["in.txt"]],
    ["bs=2 status=none", "xy"],
    ["conv=ucase status=none", FILES["in.txt"]],
    ["conv=lcase status=none", FILES["upper.txt"]],
    ["bs=3 conv=sync status=none", FILES["five.txt"]],
  ]) {
    r = await b.exec(`dd ${args}`, { stdin: input });
    assert.equal(r.exitCode, 0, args);
    assert.equal(r.stdout, host("dd", args.split(" "), input), args);
  }
});

test("dd supports size suffixes, /dev/null, seek, and conv=notrunc", async () => {
  const b = dataBash();
  for (const bs of ["1c", "2w", "1b", "1k", "1K", "1M"]) {
    const r = await b.exec(`dd if=five.txt bs=${bs} status=none`);
    assert.deepEqual([r.exitCode, r.stdout], [0, "abcde"], `bs=${bs}`);
  }
  assert.deepEqual([(await b.exec("dd if=/dev/null status=none")).stdout, (await b.exec("dd if=in.txt of=/dev/null status=none")).exitCode], ["", 0]);
  let r = await b.exec("printf 'XXXXXXXXXXXXXXXXXXXX' > keep.txt && dd if=five.txt of=keep.txt bs=4 seek=2 conv=notrunc status=none && cat keep.txt");
  assert.equal(r.stdout, "XXXXXXXXabcdeXXXXXXX");
  r = await b.exec("printf 'XXXXXXXXXXXXXXXXXXXX' > trunc.txt && dd if=five.txt of=trunc.txt bs=4 seek=2 status=none && cat trunc.txt");
  assert.equal(r.stdout, "XXXXXXXXabcde");
  r = await b.exec("printf 'XXXXXXXXXXXXXXXXXXXX' > beyond.txt && dd if=five.txt of=beyond.txt bs=4 seek=10 status=none && cat beyond.txt");
  assert.equal(r.stdout, "XXXXXXXXXXXXXXXXXXXX" + "\0".repeat(20) + "abcde");
  r = await b.exec("printf 'XXXXXXXXXXXXXXXXXXXX' > zero.txt && dd if=five.txt of=zero.txt bs=4 seek=0 status=none && cat zero.txt");
  assert.equal(r.stdout, "abcde");
  r = await b.exec("printf 'XXXXXXXXXXXXXXXXXXXX' > emptyseek.txt && dd if=/dev/null of=emptyseek.txt bs=4 seek=2 status=none && cat emptyseek.txt");
  assert.equal(r.stdout, "XXXXXXXX");
  r = await b.exec("printf 'XXXXXXXXXXXXXXXXXXXX' > emptybeyond.txt && dd if=/dev/null of=emptybeyond.txt bs=4 seek=10 status=none && cat emptybeyond.txt");
  assert.equal(r.stdout, "XXXXXXXXXXXXXXXXXXXX" + "\0".repeat(20));
  r = await b.exec("dd if=five.txt of=fresh.txt bs=4 seek=2 status=none && cat fresh.txt");
  assert.equal(r.stdout, "\0".repeat(8) + "abcde");
});

test("dd prints transfer summary unless status=none", async () => {
  const b = dataBash();
  const r = await b.exec("dd if=in.txt of=sum.txt bs=3");
  assert.deepEqual([r.exitCode, r.stdout], [0, ""]);
  assert.match(r.stderr, /^4\+0 records in\n4\+0 records out\n12 bytes copied, 0 s, /);
  assert.equal((await b.exec("dd if=in.txt of=s2.txt bs=3 status=none")).stderr, "");
  assert.equal((await b.exec("dd if=in.txt of=s3.txt bs=3 status=noxfer")).stderr, "4+0 records in\n4+0 records out\n");
  assert.match((await b.exec("dd if=five.txt bs=3")).stderr, /^1\+1 records in\n1\+1 records out\n5 bytes copied, /);
});

test("dd error paths and help/version", async () => {
  const b = dataBash();
  for (const [cmd, re] of [
    ["dd if=nope status=none", /No such file or directory/],
    ["dd bs=x", /invalid number/],
    ["dd bs=0", /invalid number/],
    ["dd conv=bogus", /invalid conversion/],
    ["dd conv=", /invalid conversion/],
    ["dd conv=ucase,lcase", /cannot combine/],
    ["dd status=bogus", /invalid status level/],
    ["dd foo=bar", /unrecognized operand/],
    ["dd if=in.txt of=. status=none", /Is a directory/],
  ]) {
    const r = await b.exec(cmd);
    assert.equal(r.exitCode, 1, cmd);
    assert.match(r.stderr, re, cmd);
  }
  assert.equal((await b.exec("dd --help")).exitCode, 0);
  assert.match((await b.exec("dd --version")).stdout, /^dd /);
});

// --- xxd ---

test("xxd formatting options match host xxd byte for byte", async () => {
  const b = dataBash();
  for (const [flags, input] of [
    ["", FILES["in.txt"]],
    ["", FILES["alphabet.txt"]],
    ["-c 8 -g 1", FILES["alphabet.txt"]],
    ["-g 4", FILES["alphabet.txt"]],
    ["-g 0", FILES["alphabet.txt"]],
    ["-c 0 -g 0", FILES["alphabet.txt"]],
    ["-c 10 -g 4", FILES["alphabet.txt"]],
    ["-c 3 -g 2", FILES["in.txt"]],
    ["-c 5 -g 3", FILES["in.txt"]],
    ["-p", FILES["alphabet.txt"]],
    ["-p -c 0", FILES["alphabet.txt"]],
    ["-ps -c 8", FILES["alphabet.txt"]],
    ["-u", FILES["in.txt"]],
    ["-p -u", FILES["in.txt"]],
    ["-l 5", FILES["alphabet.txt"]],
    ["-l 0", FILES["alphabet.txt"]],
    ["-s 5 -l 4", FILES["alphabet.txt"]],
    ["-s 0x10", FILES["alphabet.txt"]],
    ["-o 16", FILES["five.txt"]],
    ["-o -5", FILES["alphabet.txt"]],
    ["-o -1 -c 4 -l 8", FILES["alphabet.txt"]],
    ["-o -5 -u", FILES["five.txt"]],
    ["-i", "ab"],
    ["-i -u", "ab"],
    ["-i -n my_var", "abcdef"],
    ["-i -n a-b.c", "abc"],
    ["-i -n my_empty", ""],
    ["-i -c 0", FILES["alphabet.txt"]],
  ]) {
    const r = await b.exec(`xxd ${flags}`, { stdin: input });
    assert.equal(r.exitCode, 0, flags);
    assert.equal(r.stdout, host("xxd", flags ? flags.split(" ") : [], input), flags);
  }
  assert.equal((await b.exec("xxd -s 100 alphabet.txt")).stdout, "");
  assert.equal((await b.exec("xxd -s -5 alphabet.txt")).stdout, "0000001f: 3536 3738 39                             56789\n");
  assert.equal((await b.exec("xxd -i in.txt")).stdout,
    "unsigned char in_txt[] = {\n  0x68, 0x65, 0x6c, 0x6c, 0x6f, 0x0a, 0x77, 0x6f, 0x72, 0x6c, 0x64, 0x0a\n};\nunsigned int in_txt_len = 12;\n");
});

test("xxd -r and -r -p roundtrip and sparse offset", async () => {
  const b = dataBash();
  assert.deepEqual([(await b.exec("xxd in.txt | xxd -r")).exitCode, (await b.exec("xxd in.txt | xxd -r")).stdout], [0, "hello\nworld\n"]);
  assert.equal((await b.exec("xxd -p alphabet.txt | xxd -r -p")).stdout, FILES["alphabet.txt"]);
  assert.equal((await b.exec("xxd bin | xxd -r | cmp - bin && echo OK")).stdout, "OK\n");
  assert.equal((await b.exec("xxd -p in.txt | xxd -r -p - rev.bin && cmp rev.bin in.txt && echo OK")).stdout, "OK\n");
  assert.equal((await b.exec("printf '00000004: 6162 6364  abcd\\n' | xxd -r")).stdout, "\0\0\0\0abcd");
  assert.equal((await b.exec("printf '6162\\n' | xxd -r -p -s 2")).stdout, "\0\0ab");
});

test("xxd error paths and help/version", async () => {
  const b = dataBash();
  assert.deepEqual([(await b.exec("xxd nope")).exitCode, (await b.exec("xxd nope")).stderr], [2, "xxd: nope: No such file or directory\n"]);
  assert.equal((await b.exec("xxd .")).exitCode, 2);
  assert.equal((await b.exec("xxd -z in.txt")).exitCode, 1);
  assert.match((await b.exec("xxd -z in.txt")).stdout, /^Usage:/);
  assert.equal((await b.exec("xxd -i -p in.txt")).exitCode, 1);
  assert.equal((await b.exec("xxd -i -r in.txt")).exitCode, 1);
  assert.equal((await b.exec("xxd -c bad in.txt")).exitCode, 1);
  assert.equal((await b.exec("xxd -s bad in.txt")).exitCode, 1);
  assert.equal((await b.exec("xxd in.txt a b")).exitCode, 1);
  assert.equal((await b.exec("xxd -h")).exitCode, 0);
  assert.match((await b.exec("xxd -v")).stdout, /^xxd /);
});

// --- shuf ---

test("shuf -e, -i, and -n are deterministic and match bounds", async () => {
  const b = dataBash();
  const r1 = await b.exec("shuf -e a b c d e");
  const r2 = await b.exec("shuf -e a b c d e");
  assert.deepEqual([r1.exitCode, r1.stdout], [0, r2.stdout]);
  assert.deepEqual(r1.stdout.trim().split("\n").sort(), ["a", "b", "c", "d", "e"]);
  assert.equal((await b.exec("shuf -i 1-1")).stdout, host("shuf", ["-i", "1-1"], ""));
  assert.equal((await b.exec("shuf -i 1-5 -n 3")).stdout.trim().split("\n").length, 3);
  assert.equal((await b.exec("shuf -i 1-5 -n 4 -n 2")).stdout.trim().split("\n").length, 2);
  assert.equal((await b.exec("shuf -i 1-3 -n 9")).stdout.trim().split("\n").length, 3);
  assert.deepEqual((await b.exec("shuf -i 1-3")).stdout.trim().split("\n").sort(), ["1", "2", "3"]);
  assert.deepEqual((await b.exec("shuf -e -- -a -b")).stdout.trim().split("\n").sort(), ["-a", "-b"]);
});

test("shuf -r, -z, stdin, file, and -o/--output", async () => {
  const b = dataBash();
  const r = await b.exec("shuf -r -n 6 -e a b");
  assert.equal(r.exitCode, 0);
  const lines = r.stdout.trim().split("\n");
  assert.equal(lines.length, 6);
  for (const l of lines) assert.match(l, /^[ab]$/);
  assert.equal((await b.exec("shuf -r -n 0 -e")).stdout, "");
  assert.equal((await b.exec("shuf -r -e")).exitCode, 1);
  assert.equal((await b.exec("shuf -r -e a b")).stdout.trim().split("\n").length, 2);
  const z = await b.exec("shuf -z -e a b c");
  assert.equal(z.exitCode, 0);
  const parts = z.stdout.split("\0");
  assert.equal(parts.pop(), "");
  assert.deepEqual(parts.sort(), ["a", "b", "c"]);
  assert.deepEqual((await b.exec("shuf", { stdin: "a\nb\nc\n" })).stdout.trim().split("\n").sort(), ["a", "b", "c"]);
  assert.deepEqual((await b.exec("shuf in.txt")).stdout.trim().split("\n").sort(), ["hello", "world"]);
  const f1 = await b.exec("shuf -e x y z -o out1.txt && cat out1.txt");
  const f2 = await b.exec("shuf -e x y z --output=out2.txt && cat out2.txt");
  assert.deepEqual([f1.exitCode, f1.stdout], [0, f2.stdout]);
  assert.deepEqual(f1.stdout.trim().split("\n").sort(), ["x", "y", "z"]);
  assert.equal((await b.exec("shuf -e x y -o -")).stdout.trim().split("\n").length, 2);
});

test("shuf error paths and help/version", async () => {
  const b = dataBash();
  for (const [cmd, re] of [
    ["shuf -i 5-1", /start exceeds end/],
    ["shuf -i abc", /invalid input range/],
    ["shuf -i 1-3 extra", /extra operand/],
    ["shuf -n x -e a", /invalid line count/],
    ["shuf --bogus", /unrecognized option/],
    ["shuf -Z", /invalid option/],
    ["shuf --random-source=f -e a", /deterministic/],
    ["shuf -e -i 1-3", /mutually exclusive/],
    ["shuf nope", /No such file or directory/],
    ["shuf .", /Is a directory/],
    ["shuf in.txt five.txt", /extra operand/],
  ]) {
    const r = await b.exec(cmd);
    assert.equal(r.exitCode, 1, cmd);
    assert.match(r.stderr, re, cmd);
  }
  assert.equal((await b.exec("shuf --help")).exitCode, 0);
  assert.match((await b.exec("shuf --version")).stdout, /^shuf /);
});
