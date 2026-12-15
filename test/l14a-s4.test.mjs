import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { Bash as BrowserBash } from "../host/browser.js";
import { Bash, ReadWriteFs, getCommandNames } from "../host/index.js";

const INTERNAL = Symbol.for("@sentropic/bash.internal");

function probed(executionLimits, extra = {}, fuel = false) {
  const last = {}; let yields = 0; let mem = () => 0n;
  const bash = new Bash({
    executionLimitProfile: "normal", executionLimits, ...extra,
    [INTERNAL]: {
      onEngine(engine) {
        mem = () => engine.usage?.().used ?? 0n;
        const wrap = (orig, force) => function (...a) {
          const r = orig.apply(this, force ? [1n] : a);
          if (r.tag === "out-of-fuel") yields++;
          if (r.tag === "done") Object.assign(last, { status: r.val.status, limit: r.val.limitName });
          return r;
        };
        engine.Fiber.prototype.run = wrap(engine.Fiber.prototype.run, fuel);
        engine.Fiber.prototype.resume = wrap(engine.Fiber.prototype.resume, false);
      },
      ...extra[INTERNAL],
    },
  });
  return { bash, last, get yields() { return yields; }, mem: () => mem() };
}

function fixture10k() {
  let state = 0x5eed1234;
  const next = () => (state = (Math.imul(1664525, state) + 1013904223) >>> 0);
  const LEVELS = ["INFO", "WARN", "ERROR", "DEBUG"];
  const SVCS = ["api", "auth", "db", "cache", "worker"];
  const WORDS = ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet", "kilo", "lima", "mike", "november", "oscar", "papa"];
  let out = "";
  for (let i = 0; i < 10000; i++) {
    const [s1, s2, s3, s4] = [next(), next(), next(), next()];
    out += `${String(i).padStart(5, "0")}\t${LEVELS[s1 >>> 30]}\t${SVCS[s2 % 5]}\t${1 + (s3 % 999)}\tmsg=${WORDS[s4 & 15]}_${String(s4 % 97).padStart(2, "0")}\n`;
  }
  return out;
}

test("S4 Group D runtime limits and negative controls", async () => {
  const p19 = probed({ maxArrayElements: 3 });
  assert.equal((await p19.bash.exec("awk '{ print NF, $1, $2, $3 }'", { stdin: "a b c\n" })).stdout, "3 a b c\n");
  for (const sc of ["awk '{ $20 = \"x\" }'", "awk '{ print NF }' <<< 'a b c d'", "awk '{ NF = 4 }'"]) {
    const r = await p19.bash.exec(sc, { stdin: "a b\n" });
    assert.deepEqual([r.exitCode, p19.last.status, p19.last.limit, r.stdout, r.stderr], [126, "limit-exceeded", "maxArrayElements", "", "awk: field element limit exceeded (3)\n"]);
  }
  const files = { "/w/a": " a  02\tZ\nb:3\n", "/w/b": "x,y\nend", "/w/fit5": "12345" };
  const p32a = probed({ maxInputBytes: 18 }, { cwd: "/w", files });
  assert.equal((await p32a.bash.exec("awk '{ print NR, $0 } END { print \"end\" }' a fit5")).stdout, "1  a  02\tZ\n2 b:3\n3 12345\nend\n");
  const r32a = await p32a.bash.exec("awk 'BEGIN { print \"pre\" } { print NR, $0 } END { print \"end\" }' a b; echo follow");
  assert.deepEqual([r32a.exitCode, p32a.last.limit, r32a.stdout, r32a.stderr], [126, "maxInputBytes", "pre\n1  a  02\tZ\n2 b:3\n", "awk: aggregate input size limit exceeded (18 bytes)\n"]);
  const p32b = probed({ maxOutputSize: 8 });
  assert.equal((await p32b.bash.exec("awk 'BEGIN { print \"1234567\" }'")).stdout, "1234567\n");
  const r32b = await p32b.bash.exec("awk 'BEGIN { print \"1234\"; print \"5678\" } END { print \"end\" }'; echo follow");
  assert.deepEqual([r32b.exitCode, p32b.last.limit, r32b.stdout], [126, "maxOutputSize", ""]);
  const p41 = probed({ maxAwkIterations: 3 }, { cwd: "/w", files });
  const r41 = await p41.bash.exec("awk 'BEGIN { print \"pre\" } { print NR, $0 } END { print \"end\" }' a b; echo follow");
  assert.deepEqual([r41.exitCode, p41.last.limit, r41.stdout, r41.stderr], [126, "maxAwkIterations", "pre\n1  a  02\tZ\n2 b:3\n3 x,y\n", "awk: record limit exceeded (3)\n"]);
  const p51 = probed({ maxStringLength: 100 });
  const r51 = await p51.bash.exec("awk 'BEGIN { print \"prior\"; OFMT = \"%200.2f\"; print 1.5 } END { print \"end\" }'; echo follow");
  assert.deepEqual([r51.exitCode, p51.last.limit, r51.stdout, r51.stderr], [126, "maxStringLength", "prior\n", "awk: printf width limit exceeded (100 bytes)\n"]);
  const p73 = probed({});
  const r73 = await p73.bash.exec("awk 'BEGIN { print (\"a\" ~ \"a{1001}\") }'");
  assert.deepEqual([r73.exitCode, p73.last.limit, r73.stderr], [126, "regex-program", "awk: regex program limit exceeded (1000)\n"]);
  assert.equal((await p73.bash.exec(`awk '/${"a".repeat(200)}/ { print 1 }'`, { stdin: `${"a".repeat(200)}\n` })).stdout, "1\n");
});

test("S4 Group 68a: host mount, lazy VFS, fuel yields, work cap, and cleanup", async () => {
  const dir = mkdtempSync(join(process.cwd(), "tmp", "awk-host-"));
  try {
    mkdirSync(join(dir, "d")); writeFileSync(join(dir, "d", "big.txt"), "10\n".repeat(300));
    const hostTags = []; let lazyCalls = 0;
    const hBash = probed({}, { cwd: "/", fs: new ReadWriteFs({ root: dir }), [INTERNAL]: { onHostCall: (q) => hostTags.push(q.tag) } });
    const hr = await hBash.bash.exec("awk '{ s += $1 } END { print s }' d/big.txt");
    assert.deepEqual([hr.exitCode, hr.stdout, hr.stderr], [0, "3000\n", ""]);
    assert.ok(hostTags.includes("fs-batch"));
    const miss = await hBash.bash.exec("awk 'BEGIN { print \"drop\" } { print $1 }' d/missing.txt");
    assert.deepEqual([miss.exitCode, miss.stdout, miss.stderr], [1, "", "awk: d/missing.txt: No such file or directory\n"]);
    const lazyTags = [];
    const lBash = probed({}, { files: { "/l.txt": () => { lazyCalls++; return "4\n".repeat(400); } }, [INTERNAL]: { onHostCall: (q) => lazyTags.push(q.tag) } });
    assert.equal((await lBash.bash.exec("awk '{ s += $1 } END { print s }' /l.txt")).stdout, "1600\n");
    assert.deepEqual([lazyCalls, lazyTags], [1, ["lazy-file"]]);
    lazyTags.length = 0;
    assert.equal((await lBash.bash.exec("awk '{ s += $1 } END { print s }' /l.txt")).stdout, "1600\n");
    assert.deepEqual([lazyCalls, lazyTags], [1, []]);
    const big = Array.from({ length: 120 }, (_, i) => `${i + 1}\n`).join("");
    const hitsA = []; const hitsB = [];
    const full = await new Bash({ files: { "/b": big }, coverage: { hit: (f) => hitsA.push(f) } }).exec("awk -F , -v k=1 '{ s += $1 } END { print s, k }' /b");
    const sliced = probed({}, { files: { "/b": big }, coverage: { hit: (f) => hitsB.push(f) } }, true);
    const fr = await sliced.bash.exec("awk -F , -v k=1 '{ s += $1 } END { print s, k }' /b");
    assert.ok(sliced.yields > 0);
    assert.deepEqual([fr.stdout, fr.stderr, fr.exitCode, hitsB], [full.stdout, full.stderr, full.exitCode, hitsA]);
    const wProbe = probed({ maxWorkUnits: 120 }, { files: { "/b": big } });
    const wr = await wProbe.bash.exec("awk 'BEGIN { print \"pre\" } { s += $1 } END { print s }' /b");
    assert.deepEqual([wr.exitCode, wProbe.last.limit, wr.stdout], [126, "maxWorkUnits", "pre\n"]);
    const before = wProbe.mem();
    assert.equal((await wProbe.bash.exec("awk 'BEGIN { print 1 }'")).stdout, "1\n");
    assert.ok(wProbe.mem() <= before + 4096n);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test("S4 registry allow-list, browser flag filter, and M4_awk reported against 8 ms", async () => {
  assert.ok(getCommandNames().includes("awk"));
  const onlyAwk = new Bash({ commands: ["awk"] });
  assert.deepEqual(onlyAwk.getCommandNames(), ["awk"]);
  assert.equal((await onlyAwk.exec("echo hi")).exitCode, 127);
  await BrowserBash.precompile(readFileSync(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url)));
  const bh = []; const nh = [];
  await new BrowserBash({ coverage: { hit: (f) => bh.push(f) } }).exec("awk -F : -v a=1 'BEGIN { print a }'");
  await new Bash({ coverage: { hit: (f) => nh.push(f) } }).exec("awk -F : -v a=1 'BEGIN { print a }'");
  assert.ok(nh.includes("cmd:flag:awk:-F") && nh.includes("cmd:flag:awk:-v"));
  assert.equal(bh.some((f) => f.startsWith("cmd:flag:")), false);
  const m4 = new Bash({ commands: ["awk"], executionLimitProfile: "normal", files: { "/data/in.txt": fixture10k() } });
  const check = await m4.exec("awk '{ sum += $4 } END { print sum }' /data/in.txt");
  assert.deepEqual([check.stdout, check.stderr, check.exitCode], ["4930326\n", "", 0]);
  for (let i = 0; i < 5; i++) await m4.exec("awk '{ sum += $4 } END { print sum }' /data/in.txt");
  const times = [];
  for (let i = 0; i < 15; i++) {
    const t0 = performance.now();
    await m4.exec("awk '{ sum += $4 } END { print sum }' /data/in.txt");
    times.push(performance.now() - t0);
  }
  times.sort((a, b) => a - b);
  const median = times[7]; const p95 = times[Math.min(times.length - 1, Math.ceil(times.length * 0.95) - 1)];
  console.log(`M4_awk median=${median.toFixed(3)}ms p95=${p95.toFixed(3)}ms`);
  // Owner rule 12/12: timing gates live in the bench job as ratios to just-bash 3.6.0; check only reports M4_awk.
  if (median > 8.0) console.log(`M4_awk median ${median.toFixed(3)}ms is over the 8.0ms reference`);
});
