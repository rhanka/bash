import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { Bash, ReadWriteFs } from "../host/index.js";

const INTERNAL = Symbol.for("@sentropic/bash.internal");
function probed(executionLimits, extra = {}) {
  const last = {}; let mem = () => 0n;
  const bash = new Bash({
    executionLimitProfile: "normal", executionLimits, ...extra,
    [INTERNAL]: {
      onEngine(e) {
        mem = () => e.usage?.().used ?? 0n;
        const w = (orig) => function (...a) {
          const r = orig.apply(this, a);
          if (r.tag === "done") Object.assign(last, { status: r.val.status, limit: r.val.limitName });
          return r;
        };
        e.Fiber.prototype.run = w(e.Fiber.prototype.run); e.Fiber.prototype.resume = w(e.Fiber.prototype.resume);
      }, ...extra[INTERNAL],
    },
  });
  return { bash, last, mem: () => mem() };
}

const FIXTURES = { "/w/a": " a  02\tZ\nb:3\n", "/w/b": "x,y\nend" };

test("S7 Group D input budget: explicit reads share the main account (63, S-L14a-4)", async () => {
  const p = probed({ maxInputBytes: 20 }, { cwd: "/w", files: { ...FIXTURES } });
  const r = await p.bash.exec("awk '{ print NR, $0 } END { print \"pre\"; print (getline v < \"b\"), v; print \"post\" }' a b; echo follow");
  assert.deepEqual([r.exitCode, p.last.status, p.last.limit, r.stdout, r.stderr],
    [126, "limit-exceeded", "maxInputBytes", "1  a  02\tZ\n2 b:3\n3 x,y\n4 end\npre\n", "awk: aggregate input size limit exceeded (20 bytes)\n"]);
  const q = probed({ maxInputBytes: 20 }, { cwd: "/w", files: { ...FIXTURES } });
  const ok = await q.bash.exec("awk 'BEGIN { print (getline v < \"b\"), v; print (getline v < \"b\"), v }'");
  assert.deepEqual([ok.exitCode, ok.stdout, ok.stderr], [0, "1 x,y\n1 end\n", ""]);
});

test("S7 Group D descriptor cap: retained cursors are bounded (63b, S-L14a-3)", async () => {
  const p = probed({ maxFileDescriptors: 2 }, { cwd: "/w", files: { "/w/b": "x,y\nend", "/w/c": "c1\nc2\n", "/w/d": "d1\nd2\n" } });
  const r = await p.bash.exec("awk 'BEGIN { print (getline v < \"b\"), v; print (getline v < \"c\"), v; print (getline v < \"d\"), v; print \"done\" }'; echo follow");
  assert.deepEqual([r.exitCode, p.last.status, p.last.limit, r.stdout, r.stderr],
    [126, "limit-exceeded", "maxFileDescriptors", "1 x,y\n1 c1\n", "awk: file cursor limit exceeded (2)\n"]);
  const q = probed({ maxFileDescriptors: 2 }, { cwd: "/w", files: { "/w/b": "x,y\nend" } });
  assert.equal((await q.bash.exec("awk 'BEGIN { print (getline v < \"b\"), v; print (getline v < \"./b\"), v }'")).stdout, "1 x,y\n1 end\n");
});

test("S7 first-open suspension resumes in print args, while conditions and for steps", async () => {
  const p = probed({}, { cwd: "/w", files: { ...FIXTURES } });
  assert.equal((await p.bash.exec("awk 'BEGIN { i=0; print i++, (getline v < \"b\"), i, v }'")).stdout, "0 1 1 x,y\n");
  assert.equal((await p.bash.exec("awk 'BEGIN { while ((getline v < \"b\") > 0) print v }'")).stdout, "x,y\nend\n");
  assert.equal((await p.bash.exec("awk 'BEGIN { for (i=0; i<2; (i++, (getline v < \"b\") > 0)) print i, \"[\" v \"]\" }'")).stdout, "0 []\n1 [x,y]\n");
  assert.equal((await p.bash.exec("awk 'function f() { return (getline v < \"b\") } BEGIN { print f(), v; print f(), v }'")).stdout, "1 x,y\n1 end\n");
});

test("S7 host and lazy files open through the suspended metered read", async () => {
  const dir = mkdtempSync(join(process.cwd(), "tmp", "awk-s7-host-"));
  try {
    writeFileSync(join(dir, "h.txt"), "7\n".repeat(50));
    const hostTags = [];
    const hBash = probed({}, { cwd: "/", fs: new ReadWriteFs({ root: dir }), [INTERNAL]: { onHostCall: (q) => hostTags.push(q.tag) } });
    const hr = await hBash.bash.exec("awk 'BEGIN { while ((getline v < \"h.txt\") > 0) s += v; print s }'");
    assert.deepEqual([hr.exitCode, hr.stdout, hr.stderr], [0, "350\n", ""]);
    assert.ok(hostTags.includes("fs-batch"));
    let lazyCalls = 0;
    const lBash = probed({}, { files: { "/l.txt": () => { lazyCalls++; return "4\n".repeat(400); } } });
    const lr = await lBash.bash.exec("awk 'BEGIN { while ((getline v < \"/l.txt\") > 0) s += v; print s }'");
    assert.deepEqual([lr.exitCode, lr.stdout, lr.stderr], [0, "1600\n", ""]);
    assert.equal(lazyCalls, 1);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test("S7 getline loops keep references balanced over long runs", async () => {
  const p = probed({}, { cwd: "/w", files: { "/w/f": "x\n".repeat(2000) } });
  const prog = "awk 'BEGIN { for (i = 0; i < 2000; i++) { r = (getline v < \"f\"); printf \"%d\", r > \"out\" } }'";
  assert.equal((await p.bash.exec(prog)).exitCode, 0);
  const before = p.mem();
  assert.equal((await p.bash.exec(prog)).exitCode, 0);
  assert.ok(p.mem() <= before + 8192n);
  const q = probed({}, {});
  const main = "awk '{ n++; while ((getline) > 0) n++ } END { print n }'";
  assert.equal((await q.bash.exec(main, { stdin: "y\n".repeat(2000) })).stdout, "2000\n");
  const beforeMain = q.mem();
  assert.equal((await q.bash.exec(main, { stdin: "y\n".repeat(2000) })).stdout, "2000\n");
  assert.ok(q.mem() <= beforeMain + 8192n);
});

test("S7 reads through nested calls suspend on lazy files without replay", async () => {
  let opens = 0;
  const p = probed({}, { files: { "/input": () => { opens++; return "first\nsecond\n"; } } });
  const r = await p.bash.exec(`awk 'function readit(p) { print ++n, (getline v < p); return v }
    function wrap(p) { return readit(p) }
    BEGIN { print i++, wrap("/input"), i++, wrap("/input"), n }'`);
  assert.deepEqual([opens, r.exitCode, r.stdout, r.stderr], [1, 0, "1 1\n2 1\n0 first 1 second 2\n", ""]);
});

test("S7 pipe children have empty stdin and share input, depth and descriptor caps", async () => {
  const p = probed({});
  const main = await p.bash.exec(`awk 'BEGIN {print ("cat" | getline x)} {print NR,$0}'`, { stdin: "parent\n" });
  assert.deepEqual([main.exitCode, main.stdout, main.stderr], [0, "0\n1 parent\n", ""]);
  for (const [limits, body, stdout, name] of [
    [{ maxInputBytes: 4 }, 'print "pre"; print ("echo 1234" | getline x)', "pre\n", "maxInputBytes"],
    [{ maxFileDescriptors: 1 }, 'print ("echo ok" | getline x),x;print (getline x < "/f")', "1 ok\n", "maxFileDescriptors"],
    [{ maxExecDepth: 1 }, 'print ("bash -c \\"echo ok\\"" | getline x)', "", "maxExecDepth"],
  ]) {
    const q = probed(limits, { files: { "/f": "record\n" } });
    const r = await q.bash.exec(`awk 'BEGIN {${body}}'; echo after`);
    assert.deepEqual([r.exitCode, q.last.status, q.last.limit, r.stdout], [126, "limit-exceeded", name, stdout]);
  }
});

test("S7 one-unit slices preserve main and explicit cursors through nested commands and range endpoints", async () => {
  let yields = 0;
  for (const name of ["80-getline-inputs", "81-capture-lease", "83-range-getline", "84-shared-stdin", "88-timeout-stdin",
    "89-inherited-stdin", "89b-script-stdin", "90-descriptor-stdin",
    "91-section-readers", "92-nested-read", "93-stdin-readers", "94-cursor-lifetime", "96-cursor-controls"]) {
    const load = suffix => JSON.parse(readFileSync(new URL(
      `cases/l14a-s7/${name}.${suffix}.json`, import.meta.url), "utf8"));
    const { cwd, env, files, steps } = load("case");
    const expected = load("snap").steps;
    const bash = new Bash({
      cwd, env, files,
      [INTERNAL]: {
        onEngine(e) {
          const run = e.Fiber.prototype.run;
          e.Fiber.prototype.run = function () {
            const result = run.call(this, 1n);
            if (result.tag === "out-of-fuel") yields++;
            return result;
          };
        },
      },
    });
    for (const [i, { script, stdin }] of steps.entries()) {
      const { stdout, stderr, exitCode } = expected[i];
      const r = await bash.exec(script, { stdin });
      assert.deepEqual([r.stdout, r.stderr, r.exitCode], [stdout, stderr, exitCode], script);
    }
  }
  assert.ok(yields > 0);
});
