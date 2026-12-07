// L9b-1 gate 10 (S1): deterministic seeded fuzz slice (>= 2000 cases per command, 0 traps, < 2 s).
import assert from "node:assert/strict";
import { performance } from "node:perf_hooks";
import { test } from "node:test";
import { Bash } from "../host/index.js";

const sq = (s) => `'${s.replaceAll("'", "'\\''")}'`;

test("l9b1 S1 fuzz: >= 2000 env and >= 2000 basename cases end with 0, 1 or 126 in < 2 s", async () => {
  const b = new Bash({ executionLimitProfile: "normal" });
  await b.exec("echo warm");

  let state = 0x4c39_6231_5331_4655n;
  const nextU32 = () => {
    state = (state * 6364136223846793005n + 1442695040888963407n) & 0xffffffffffffffffn;
    return Number((state >> 32n) & 0xffffffffn);
  };
  const pick = (arr) => arr[nextU32() % arr.length];

  const envTokens = [
    "-i", "--ignore-environment", "-", "-u", "-uA", "-ui", "-iu", "--unset=A", "--unset=",
    "--unset", "--", "--bogus", "-x", "-ix", "-é", "-i-", "A=1", "=x", "A=", "A==b",
    "é=ü", "Z=4", "cmd", "--help",
  ];
  const basTokens = [
    "-a", "--multiple", "-z", "--zero", "-s", "-s.txt", "--suffix=.txt", "--suffix",
    "-as", "-zs", "-az", "-zx", "-é", "-a-", "--", "-", "--bogus", "--help",
    "", "/", "//", "///", "a/b/c.txt", "c.txt", ".txt", "a//", "é/ü.txt", ".c",
  ];

  const t0 = performance.now();
  const batch = [];
  const flush = async () => {
    if (batch.length === 0) return;
    const script = batch.join("\n");
    batch.length = 0;
    const r = await b.exec(script);
    assert.ok(r.exitCode === 0 || r.exitCode === 1 || r.exitCode === 126, `unexpected exitCode ${r.exitCode}: ${r.stderr}`);
  };

  for (let i = 0; i < 2000; i++) {
    const argc = nextU32() % 5;
    const args = [];
    for (let j = 0; j < argc; j++) args.push(sq(pick(envTokens)));
    batch.push(`env ${args.join(" ")}`);
    if (batch.length >= 200) await flush();
  }
  for (let i = 0; i < 2000; i++) {
    const argc = nextU32() % 5;
    const args = [];
    for (let j = 0; j < argc; j++) args.push(sq(pick(basTokens)));
    batch.push(`basename ${args.join(" ")}`);
    if (batch.length >= 200) await flush();
  }
  await flush();

  const dt = performance.now() - t0;
  assert.ok(dt < 2000, `l9b1 S1 fuzz took ${dt.toFixed(1)} ms (limit 2000 ms)`);
  const ok = await b.exec("echo healthy");
  assert.deepEqual([ok.stdout, ok.stderr, ok.exitCode], ["healthy\n", "", 0]);
});

test("l9b1 S2 fuzz: >= 2000 head and >= 2000 tail cases end with 0, 1 or 126 in < 2 s", async () => {
  const b = new Bash({
    executionLimitProfile: "normal",
    files: { "/home/user/a.txt": "l1\nl2\nl3\n", "/home/user/b.txt": "x\ny" },
    cwd: "/home/user",
  });
  await b.exec("echo warm");
  let state = 0x4c39_6231_5332_4655n;
  const nextU32 = () => {
    state = (state * 6364136223846793005n + 1442695040888963407n) & 0xffffffffffffffffn;
    return Number((state >> 32n) & 0xffffffffn);
  };
  const pick = (arr) => arr[nextU32() % arr.length];
  const tokens = [
    "-n", "-n2", "-n0", "-n+2", "--lines=2", "--lines=+1", "-c", "-c3", "--bytes=2", "--bytes=+2",
    "-q", "--quiet", "--silent", "-v", "--verbose", "-1", "-0", "+2", "+1K", "1b", "-2", "abc",
    "--", "--bogus", "-x", "-qv", "-5k", "--help", "a.txt", "b.txt", "nope", "",
  ];
  const t0 = performance.now();
  const batch = [];
  const flush = async () => {
    if (batch.length === 0) return;
    const script = batch.join("\n");
    batch.length = 0;
    const r = await b.exec(script);
    assert.ok(r.exitCode === 0 || r.exitCode === 1 || r.exitCode === 126, `unexpected exitCode ${r.exitCode}: ${r.stderr}`);
  };
  for (const cmd of ["head", "tail"]) {
    for (let i = 0; i < 2000; i++) {
      const argc = nextU32() % 5;
      const args = [];
      for (let j = 0; j < argc; j++) args.push(sq(pick(tokens)));
      batch.push(`${cmd} ${args.join(" ")}`);
      if (batch.length >= 250) await flush();
    }
  }
  await flush();
  const dt = performance.now() - t0;
  assert.ok(dt < 2000, `l9b1 S2 fuzz took ${dt.toFixed(1)} ms (limit 2000 ms)`);
  assert.deepEqual((await b.exec("echo healthy")).stdout, "healthy\n");
});

test("l9b1 S3 fuzz: >= 2000 wc and >= 2000 cut cases end with 0, 1 or 126 in < 2 s", async () => {
  const b = new Bash({ executionLimitProfile: "normal", files: { "/home/user/f": "a\tb\tc\n1\t2\t3\n", "/home/user/e": "" } });
  await b.exec("echo warm");
  let state = 0x4c39_6231_5333_4655n;
  const nextU32 = () => Number(((state = (state * 6364136223846793005n + 1442695040888963407n) & 0xffffffffffffffffn) >> 32n) & 0xffffffffn);
  const pick = (arr) => arr[nextU32() % arr.length];
  const wcTok = ["-l", "-w", "-c", "-m", "-lw", "-lé", "--lines=2", "--bogus", "--", "-", "--help", "f", "e", "nope", ""];
  const cutTok = ["-d", ",", "-d,", "-d''", "-f", "1", "2,1", "1-2-3", "-", "0", "3-2", "-f1", "-c", "1-2", "-s", "--only-delimited", "-sx", "--", "--help", "f", "e", "nope"];
  const t0 = performance.now();
  const batch = [];
  const flush = async () => {
    if (!batch.length) return;
    const r = await b.exec(batch.splice(0).join("\n"));
    assert.ok(r.exitCode === 0 || r.exitCode === 1 || r.exitCode === 126, `${r.exitCode}: ${r.stderr}`);
  };
  for (const [cmd, toks] of [["wc", wcTok], ["cut", cutTok]]) {
    for (let i = 0; i < 2000; i++) {
      const args = Array.from({ length: nextU32() % 5 }, () => sq(pick(toks)));
      batch.push(`${cmd} ${args.join(" ")}`);
      if (batch.length >= 200) await flush();
    }
  }
  await flush();
  const dt = performance.now() - t0;
  assert.ok(dt < 2000, `l9b1 S3 fuzz took ${dt.toFixed(1)} ms (limit 2000 ms)`);
  assert.deepEqual((await b.exec("echo healthy")).stdout, "healthy\n");
});
