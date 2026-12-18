import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { Bash, ReadWriteFs } from "../host/index.js";

const INTERNAL = Symbol.for("@sentropic/bash.internal");
function probed(executionLimits, extra = {}, sliced = false) {
  const last = {}; let yields = 0; let mem = () => 0n;
  const bash = new Bash({
    executionLimitProfile: "normal", executionLimits, ...extra,
    [INTERNAL]: {
      onEngine(e) {
        mem = () => e.usage?.().used ?? 0n;
        const w = (orig, force) => function (...a) {
          const r = orig.apply(this, force ? [1n] : a);
          if (r.tag === "out-of-fuel") yields++;
          if (r.tag === "done") Object.assign(last, { status: r.val.status, limit: r.val.limitName });
          return r;
        };
        e.Fiber.prototype.run = w(e.Fiber.prototype.run, sliced); e.Fiber.prototype.resume = w(e.Fiber.prototype.resume);
      }, ...extra[INTERNAL],
    },
  });
  return { bash, last, get yields() { return yields; }, mem: () => mem() };
}

test("S6 Group D runtime limits: call depth 47, printf caps 51b, descriptors", async () => {
  // S-L14a-3: the depth cap counts user-function frames. The reference defers the cap to
  // script nesting, so the 12-deep probe of the D slice succeeds there; the divergence is
  // recorded for S-L14a-3 and this row pins the documented behaviour.
  const p47 = probed({ maxCallDepth: 4 });
  assert.equal((await p47.bash.exec("awk 'function f(n) { return n <= 0 ? 0 : 1 + f(n - 1) } BEGIN { print f(3) }'")).stdout, "3\n");
  const r47 = await p47.bash.exec(
    "awk 'function f(n) { return 1 + f(n + 1) } BEGIN { print \"pre\"; print f(0); print \"post\" } END { print \"end\" }'; echo follow"
  );
  assert.deepEqual([r47.exitCode, p47.last.status, p47.last.limit, r47.stdout, r47.stderr],
    [126, "limit-exceeded", "maxCallDepth", "pre\n", "awk: awk: recursion depth exceeded maximum (4)\n"]);

  const p51 = probed({ maxStringLength: 100 });
  assert.equal((await p51.bash.exec("awk 'BEGIN { printf \"[%60d]\\n\", 1 }'")).stdout, `[${" ".repeat(59)}1]\n`);
  const r51 = await p51.bash.exec("awk 'BEGIN { printf \"%200d\", 1 }'");
  assert.deepEqual([r51.exitCode, p51.last.status, p51.last.limit, r51.stdout, r51.stderr],
    [126, "limit-exceeded", "maxStringLength", "", "awk: printf width limit exceeded (100 bytes)\n"]);
  const p51o = probed({ maxOutputSize: 20 });
  const r51o = await p51o.bash.exec("awk 'BEGIN { print \"prior\"; printf \"%100d\\n\", 1 }'");
  assert.deepEqual([r51o.exitCode, p51o.last.limit, r51o.stdout, r51o.stderr],
    [126, "maxOutputSize", "prior\n", "awk: printf width limit exceeded (20 bytes)\n"]);
  const p51d = probed({ maxStringLength: 100 });
  const r51d = await p51d.bash.exec("awk 'BEGIN { printf \"%.150f\\n\", 1.5 }'");
  assert.deepEqual([r51d.exitCode, p51d.last.limit, r51d.stderr], [126, "maxStringLength", "awk: printf precision limit exceeded (100 bytes)\n"]);
  const p51f = probed({});
  assert.equal((await p51f.bash.exec("awk 'BEGIN { printf \"%.100f|\\n\", 1.5 }'")).stdout, `1.5${"0".repeat(99)}|\n`);
  const r51f = await p51f.bash.exec("awk 'BEGIN { printf \"prior\\n\"; printf \"%.101f\\n\", 1.5 }'");
  assert.deepEqual([r51f.exitCode, p51f.last.limit, r51f.stdout, r51f.stderr],
    [126, "maxStringLength", "prior\n", "awk: printf floating-point precision limit exceeded (100 digits)\n"]);

  const pfd = probed({ maxFileDescriptors: 2 });
  assert.equal((await pfd.bash.exec("awk 'BEGIN { print \"a\" > \"o1\"; print \"b\" > \"o2\" }'; cat o1 o2")).stdout, "a\nb\n");
  const rfd = await pfd.bash.exec("awk 'BEGIN { print \"a\" > \"o1\"; print \"b\" > \"o2\"; print \"c\" > \"o3\"; print \"done\" }'");
  assert.deepEqual([rfd.exitCode, pfd.last.status, pfd.last.limit, rfd.stdout, rfd.stderr],
    [126, "limit-exceeded", "maxFileDescriptors", "", "bash: awk: redirect target limit exceeded (2)\n"]);

  const pw = probed({ maxCallDepth: 4 });
  const rw = await pw.bash.exec("awk 'function f(n) { return f(n + 1) } BEGIN { print \"w\" > \"o\"; print f(0) }'");
  assert.deepEqual([rw.exitCode, pw.last.limit, rw.stdout, rw.stderr],
    [126, "maxCallDepth", "", "awk: awk: recursion depth exceeded maximum (4)\n"]);
  assert.equal((await pw.bash.exec("cat o")).stdout, "w\n");
});

test("S6 calls keep argument and result references balanced over a long loop", async () => {
  const p = probed({});
  const prog = "awk 'function f(a, b) { a[1] = b; return \"k\" b } BEGIN { for (i = 0; i < 2000; i++) { x = f(arr, i); printf \"%d\", x > \"out\" } }'";
  assert.equal((await p.bash.exec(prog)).exitCode, 0);
  const before = p.mem();
  assert.equal((await p.bash.exec(prog)).exitCode, 0);
  assert.ok(p.mem() <= before + 8192n);
  const r = await p.bash.exec(prog);
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "", ""]);
});

test("S6 Group D redirect safety: empty, NUL, root and directory targets stay inside the VFS", async () => {
  // S-L14a-5: the reference replaced a directory and treated an empty target as the cwd;
  // every rejected target leaves the tree untouched and the action keeps running.
  const files = { "/w/a": "keep\n" };
  for (const target of ["\"\"", "\"/\"", "\"/w\"", "\"a\\0b\"", "\"/w/a/b\""]) {
    const p = probed({}, { cwd: "/w", files: { ...files } });
    const r = await p.bash.exec(`awk 'BEGIN { print "x" > ${target}; print "y" }'; echo follow; test -d /w; echo $?; cat a; ls -1 /w; ls -1 /`);
    assert.deepEqual([r.exitCode, p.last.status, r.stdout, r.stderr],
      [0, "completed", `y\nfollow\n0\nkeep\na\nbin\ndev\nproc\nusr\nw\n`, ""]);
  }
  const p = probed({}, { cwd: "/w", files: { ...files } });
  assert.equal((await p.bash.exec("awk 'BEGIN { print \"ok\" > \"o\"; print \"ok\" >> \"o\" }'; cat o")).stdout, "ok\nok\n");
  const q = probed({}, { cwd: "/w", files: { ...files } });
  const r = await q.bash.exec("awk 'BEGIN { printf \"x\" >> \"\"; printf \"y\" }'; ls -1 /w");
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "ya\n", ""]);
});

test("S6 AWK protects directory targets while uniq and time can replace them", async () => {
  const bash = new Bash({ cwd: "/w", files: { "/w/d/input": "a\na\nb\n", "/w/out/keep": "ok\n" } });
  const check = async (script, code = 0) => {
    const r = await bash.exec(script);
    assert.deepEqual([r.exitCode, r.stdout, r.stderr], [code, "", ""], script);
  };
  await check('awk \'BEGIN { print "x" > "d"; print "y" >> "out" }\'');
  await check("test -d d && test -d out");
  await check("uniq d/input d");
  await check('"time" -o out -f "%C" sh -c \'exit 5\'', 5);
  assert.equal(await bash.fs.readFile("/w/d"), "a\nb\n");
  assert.equal(await bash.fs.readFile("/w/d/input"), "a\na\nb\n");
  assert.equal(await bash.fs.readFile("/w/out"), "sh -c exit 5\n");
  assert.equal(await bash.fs.readFile("/w/out/keep"), "ok\n");
});

test("S6 raised call depth preserves output and the instance at the stack guard", async () => {
  const p = probed({ maxCallDepth: 100000 });
  const run = (body, n) => p.bash.exec(
    `awk 'function r(n){${body}} BEGIN{print "s";print r(${n})} END{print "end"}'`
  );
  const recurse = "return n == 0 ? 0 : r(n-1)";
  for (const [body, n] of [[recurse, 100], [recurse, 800], ['printf "%s", r(n+1)', 0]]) {
    const r = await run(body, n);
    assert.deepEqual([r.exitCode, p.last.status, p.last.limit, r.stdout, r.stderr],
      [126, "limit-exceeded", "maxCallDepth", "s\n", "awk: awk: recursion depth exceeded maximum (100)\n"]);
    const ok = await run(recurse, 99);
    assert.deepEqual([ok.exitCode, ok.stdout, ok.stderr], [0, "s\n0\nend\n", ""]);
  }
});

// Both initial modes, both output statements and repeated aliases share the same
// commit point. A later failure must leave exactly these bytes on this instance.
const writes = 'print "a" > "f"; printf "%s", "b" >> "g"; printf "c" > "./f"; print "d" >> "./g"';
async function checkWrites(bash) {
  const r = await bash.exec("cat f g; test ! -e later");
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "a\ncseedbd\n", ""]);
}

test("S6 completed redirects survive every later runtime stop", async () => {
  const rows = [
    ["maxOutputSize", 64, 'for(i=0;i<20;i++) print "0123456789"'],
    ["maxFileDescriptors", 2, 'print "x" > "later"'],
    ["maxWorkUnits", 10000, "for(i=0;i<50000;i++) x++"],
    ["maxAwkIterations", 3, "while(1) x++"],
    ["maxArrayElements", 3, "for(i=0;i<4;i++) a[i]=i"],
    ["maxCallDepth", 4, "recurse()"],
    ["maxStringLength", 256, 'printf "%300d", 1'],
    [null, 2, "system()"],
    [null, 7, "exit 7"],
  ];
  for (const [name, n, stop] of rows) {
    const p = probed(name ? { [name]: n } : {});
    await p.bash.exec("echo old > f; printf seed > g");
    const r = await p.bash.exec(`awk 'function recurse(){recurse()} BEGIN {${writes}; ${stop}; print "bad" > "later"}'`);
    assert.equal(r.exitCode, name ? 126 : n, stop);
    if (name) assert.equal(p.last.limit, name);
    assert.equal(r.stdout, "");
    await checkWrites(p.bash);
  }
});

test("S6 output overflow keeps the record whose redirect preceded the failed print", async () => {
  const p = probed({ maxOutputSize: 64 });
  const r = await p.bash.exec('awk \'{print "seen " $0 > "log"; print "0123456789"}\'', { stdin: "a\nb\nc\nd\ne\nf\ng\n" });
  assert.deepEqual([r.exitCode, p.last.limit, r.stdout], [126, "maxOutputSize", ""]);
  assert.equal((await p.bash.exec("cat log")).stdout, "seen a\nseen b\nseen c\nseen d\nseen e\nseen f\n");
});

for (const phase of ["BEGIN", "", "END"]) {
  for (const reason of ["abort", "deadline"]) {
    test(`S6 ${reason} during a nested call in ${phase || "a rule"} keeps only finished redirects`, async () => {
      const p = probed({ maxExecutionTimeMs: reason === "deadline" ? 200 : 3000 });
      await p.bash.exec("echo old > f; printf seed > g");
      const ac = new AbortController();
      const timer = reason === "abort" ? setTimeout(() => ac.abort(), 50) : undefined;
      try {
        const r = await p.bash.exec(`awk '
          function busy(  i,j) { ${writes}; for(i=0;i<99999;i++) for(j=0;j<99999;j++) x++ }
          function wrap() { return 1 + busy() }
          ${phase} { printf "%s", wrap() > "later" }'`, { stdin: "one\n", signal: ac.signal });
        assert.deepEqual([r.exitCode, r.stdout, r.stderr], [124, "", "bash: execution aborted\n"]);
        assert.equal(ac.signal.aborted, reason === "abort");
        await checkWrites(p.bash);
      } finally { clearTimeout(timer); }
    });
  }
}

test("S6 returning from nested calls releases local arrays and preserves forwarded ones", async () => {
  const p = probed({ maxArrayElements: 1201 });
  const r = await p.bash.exec(`awk '
    function inner(a, b, i) {
      for(i=0;i<600;i++) { a[i]=i; b[i]=2*i }
      return b[599]
    }
    function outer(a, local) {
      a[0]=inner(local)
      return local[599]+a[0]
    }
    BEGIN { print outer(global), outer(global), global[0] }'`);
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "1797 1797 1198\n", ""]);
});

test("S6 long argument lists bind, return and restore once across slices", async () => {
  const p = probed({}, {}, true);
  const names = Array.from({ length: 193 }, (_, i) => `p${i}`);
  const r = await p.bash.exec(`awk '
    function f(${names.join(",")}) { return p0 ":" p64 ":" p128 ":" p192 }
    BEGIN { p64=777; print f(${names.map(() => "++i").join(",")}), i, p64 }'`);
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "1:65:129:193 193 777\n", ""]);
  assert.ok(p.yields > 0);
});

test("S6 one-unit slices replay the call-site oracle without repeating any side effect", async () => {
  const load = suffix => JSON.parse(readFileSync(new URL(
    `cases/l14a-s6/47f-call-continuations.${suffix}.json`, import.meta.url), "utf8"));
  const { steps, cwd } = load("case");
  const snap = load("snap");
  const p = probed({}, { cwd }, true);
  for (const [i, { script, stdin }] of steps.entries()) {
    const { stdout, stderr, exitCode } = snap.steps[i];
    const r = await p.bash.exec(script, { stdin });
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [stdout, stderr, exitCode], script);
  }
  assert.ok(p.yields > 500, `only ${p.yields} suspensions`);
});

test("S6 for-in calls resume through host writes and a later file open", async () => {
  const root = mkdtempSync(join(process.cwd(), "tmp", "awk-writes-"));
  try {
    const tags = [];
    const p = probed({}, {
      cwd: "/", fs: new ReadWriteFs({ root }),
      [INTERNAL]: { onHostCall: q => tags.push(q.tag) },
    }, true);
    const r = await p.bash.exec(`awk '
      function emit(  k) { for(k in a) { print a[k] >> "src"; delete a[k] } }
      BEGIN { for(i=0;i<8;i++) a[i]=i; emit() }
      { printf "[%s]", $1 > "log" }
      END { print NR >> "log" }' src`);
    assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "", ""]);
    assert.equal(readFileSync(join(root, "log"), "utf8"), "[0][1][2][3][4][5][6][7]8\n");
    assert.ok(p.yields > 0 && tags.includes("fs-batch"));
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("S6 redirects survive source failures and record control transfers", async () => {
  const files = { "/w/in": "one\ntwo\n", "/w/big": "z".repeat(19), "/w/f": "old", "/w/g": "seed" };
  for (const [stop, operand, status] of [["next", "in", 0], ["nextfile", "in", 0], ["", "missing", 1], ["", "big", 126]]) {
    const p = probed({ maxInputBytes: 18 }, { cwd: "/w", files: { ...files } }, true);
    const script = stop
      ? `awk '{if(NR==1){ ${writes} }; ${stop}; print > "later"}' in`
      : `awk 'BEGIN { ${writes} } { print > "later" }' ${operand}`;
    const r = await p.bash.exec(script);
    assert.equal(r.exitCode, status, script);
    if (status === 126) assert.equal(p.last.limit, "maxInputBytes");
    await checkWrites(p.bash);
  }
});

test("S6 long file records leave stdout and formatter limits intact", async () => {
  const p = probed({ maxOutputSize: 64 }, {}, true);
  const line = "x".repeat(5003);
  const r = await p.bash.exec(`awk '{ print > "copy" } END { print "ok" }'`, { stdin: line + "\nsecond\n" });
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "ok\n", ""]);
  assert.equal((await p.bash.exec("wc -c < copy")).stdout, "5011\n");
  for (const stmt of ['print s', 'printf "%s", s > "bad"']) {
    const fail = await p.bash.exec(`awk 'BEGIN { s="${"y".repeat(65)}"; print "saved" >> "copy"; ${stmt} }'`);
    assert.deepEqual([fail.exitCode, p.last.limit, fail.stdout], [126, "maxOutputSize", ""]);
    if (stmt.startsWith("printf")) assert.match(fail.stderr, /formatted string size limit exceeded \(64 bytes\)/);
  }
  assert.equal((await p.bash.exec("test ! -e bad && wc -c < copy")).stdout, "5023\n");
});

test("S6 a single file record exceeding the volume reports the filesystem limit", async () => {
  const p = probed({ maxFileSystemBytes: 8192, maxOutputSize: 64 });
  const r = await p.bash.exec(`awk '{ print > "out" }'`, { stdin: "x".repeat(8192) });
  assert.deepEqual([r.exitCode, p.last.limit, r.stdout], [126, "maxFileSystemBytes", ""]);
  assert.equal((await p.bash.exec("test ! -e out")).exitCode, 0);
});

test("S6 deleting and reusing array slots preserves other keys through rehash", async () => {
  const p = probed({ maxArrayElements: 2048 });
  const r = await p.bash.exec(`awk '
    function replaceKeys(a, b, i) {
      for(i=0;i<1024;i++) { a[i]="v" i; b[i]="b" i }
      for(i=1;i<1024;i+=2) { delete a[i]; b[i+1024]="new" i }
      for(i=0;i<1024;i++) {
        if (b[i] != ("b" i)) bad++
        if (i%2 ? ((i in a) || b[i+1024] != ("new" i)) : a[i] != ("v" i)) bad++
      }
    }
    BEGIN { replaceKeys(g); replaceKeys(g); print bad+0, g[1022], (1023 in g) }'`);
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "0 v1022 0\n", ""]);
});

test("S6 local array operations and returns share the scalar control work budget", async () => {
  // Under this shared budget a scan of even the empty buckets per call would
  // cost over 600,000 units. Include the scalar control and a cleared table.
  const p = probed({ maxWorkUnits: 300000 });
  for (const body of [
    "x=i; y=i+1; return y",
    "x[1]=i; x[2]=i+1; return x[2]",
    "x[1]=i; delete x; x[2]=i+1; return x[2]",
    "x[1]=i; for(k in x) y=x[k]; return y+1",
  ]) {
    const r = await p.bash.exec(`awk '
      function key(i, x,y,k) { ${body} }
      BEGIN {
        for(i=0;i<5000;i++) g[i]=i
        for(i=0;i<1500;i++) a+=key(i)
        print a, g[4999]
        delete g
        for(i=0;i<1000;i++) b+=key(i)
        print b
      }'`);
    assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "1125750 4999\n500500\n", ""], body);
  }
});

test("S6 local snapshots keep numeric and insertion order across deletion and nested calls", async () => {
  const p = probed({}, {}, true);
  const r = await p.bash.exec(`awk '
    function fill(a, tmp, i) {
      for(i=0;i<130;i++) { a["k" i]=i; a[129-i]=i; tmp[i]=i }
      delete a["k1"]; a["k1"]=1; a["k2"]=2
    }
    function visit(a, k) {
      fill(a)
      for(k in a) {
        print k
        if (k == 0) { delete a; fill(other) }
      }
      print (0 in a)
    }
    BEGIN { visit(); visit() }'`);
  const keys = Array.from({ length: 130 }, (_, i) => i);
  const order = [...keys, ...keys.filter(i => i !== 1).map(i => "k" + i), "k1", 0].join("\n") + "\n";
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, order.repeat(2), ""]);
  assert.ok(p.yields > 100);
});
