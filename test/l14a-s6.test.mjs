import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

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
