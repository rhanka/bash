// File predicates of `test`, `[`, and `[[ ]]` across directories, regular files, symlinks,
// and missing paths, on the kernel VFS, a host-mounted InMemoryFs, and a MountableFs host mount.
import { test } from "node:test";
import assert from "node:assert/strict";
import { InMemoryFs, MountableFs } from "../host/index.js";
import { bash } from "./kt.mjs";

async function seedTree(fs) {
  await fs.mkdir("/d", { recursive: true });
  await fs.writeFile("/f", "content");
  await fs.writeFile("/empty", "");
  await fs.writeFile("/exec", "#!/bin/sh\n");
  await fs.chmod("/exec", 0o755);
  await fs.writeFile("/none", "x");
  await fs.chmod("/none", 0o000);
  await fs.symlink("/f", "/link");
  await fs.symlink("/missing", "/dangling");
  return fs;
}

// Predicate -> expected exit status on [/d, /f, /empty, /exec, /none, /link, /dangling, /missing].
const MATRIX = [
  ["-d", [0, 1, 1, 1, 1, 1, 1, 1]],
  ["-e", [0, 0, 0, 0, 0, 0, 1, 1]],
  ["-a", [0, 0, 0, 0, 0, 0, 1, 1]],
  ["-f", [1, 0, 0, 0, 0, 0, 1, 1]],
  ["-r", [0, 0, 0, 0, 1, 0, 1, 1]],
  ["-w", [0, 0, 0, 0, 1, 0, 1, 1]],
  ["-x", [0, 1, 1, 0, 1, 1, 1, 1]],
  ["-s", [1, 0, 1, 0, 0, 0, 1, 1]],
  ["-L", [1, 1, 1, 1, 1, 0, 0, 1]],
  ["-h", [1, 1, 1, 1, 1, 0, 0, 1]],
];

const PATHS = ["/d", "/f", "/empty", "/exec", "/none", "/link", "/dangling", "/missing"];

const MODES = [
  ["kernel VFS (shared)", async () => ({ b: bash({ fs: await seedTree(new InMemoryFs()), isolation: "shared" }), prefix: "" })],
  ["host-mounted InMemoryFs (separate)", async () => ({ b: bash({ fs: await seedTree(new InMemoryFs()) }), prefix: "" })],
  ["MountableFs host mount", async () => ({
    b: bash({ fs: new MountableFs({ mounts: [{ mountPoint: "/m", filesystem: await seedTree(new InMemoryFs()) }] }) }),
    prefix: "/m",
  })],
];

for (const [label, create] of MODES) {
  test(`every file predicate matches across test, [, and [[ ]] on ${label}`, async () => {
    const { b, prefix } = await create();
    const list = PATHS.map((p) => `${prefix}${p}`).join(" ");
    for (const [op, want] of MATRIX) {
      const r = await b.exec(
        `for p in ${list}; do test ${op} "$p"; echo -n "$? "; [ ${op} "$p" ]; echo -n "$? "; [[ ${op} "$p" ]]; echo $?; done`,
      );
      assert.equal(r.stderr, "", `${label} ${op}`);
      const expected = want.map((w) => `${w} ${w} ${w}\n`).join("");
      assert.equal(r.stdout, expected, `${label} ${op}`);
    }
    // Empty path and NUL-containing path are always false on all three forms.
    const empty = await b.exec(
      `test -d ""; echo -n "$? "; [ -e "" ]; echo -n "$? "; [[ -d "" ]]; echo $?; ` +
      `test -d $'${prefix}/d\\x00x'; echo -n "$? "; [ -e $'${prefix}/f\\x00x' ]; echo -n "$? "; [[ -f $'${prefix}/f\\x00x' ]]; echo $?`,
    );
    assert.equal(empty.stdout, "1 1 1\n1 1 1\n", label);
  });
}

test("reported defect repro: [ -d /x ] and test -d /tmp return 0 on existing dirs", async () => {
  for (const b of [bash(), bash({ fs: new InMemoryFs() })]) {
    await b.fs.mkdir("/x", { recursive: true });
    assert.equal((await b.exec("[ -d /x ]; echo $?")).stdout, "0\n");
    assert.equal((await b.exec("test -d /x; echo $?")).stdout, "0\n");
    assert.equal((await b.exec("[[ -d /x ]]; echo $?")).stdout, "0\n");
    assert.equal((await b.exec("test -d /tmp; echo $?")).stdout, "0\n");
    assert.equal((await b.exec("[ -d /tmp ]; echo $?")).stdout, "0\n");
    assert.equal((await b.exec("[ -d /nope ]; echo $?")).stdout, "1\n");
    assert.equal((await b.exec("[ ! -d /nope ]; echo $?")).stdout, "0\n");
    assert.equal((await b.exec("[ -d /x -a -d /tmp ]; echo $?")).stdout, "0\n");
    assert.equal((await b.exec("[ -d /nope -o -d /tmp ]; echo $?")).stdout, "0\n");
  }
});

test("[[ ]] evaluates predicates, compound logic, comparisons, regex, and substitutions", async () => {
  const b = bash({ fs: await seedTree(new InMemoryFs()) });
  const cases = [
    ["[[ -d /f ]]; echo $?", "1\n"],
    ["[[ -e /missing ]]; echo $?", "1\n"],
    ["[[ -d /d && -f /f ]]; echo $?", "0\n"],
    ["[[ -d /d && -f /missing ]]; echo $?", "1\n"],
    ["[[ -d /missing || -f /f ]]; echo $?", "0\n"],
    ["[[ ! -d /f ]]; echo $?", "0\n"],
    ['[[ -d "$(echo /d)" ]]; echo $?', "0\n"],
    ["[[ abc == abc ]]; echo $?", "0\n"],
    ["[[ abc != abc ]]; echo $?", "1\n"],
    ["[[ abc =~ ^a.c$ ]]; echo $?", "0\n"],
    ["[[ abc =~ ^x ]]; echo $?", "1\n"],
    ['[[ "" -eq 0 ]]; echo $?', "0\n"],
    ["[[ 2 -lt 10 ]]; echo $?", "0\n"],
    ["[[ 10 -lt 2 ]]; echo $?", "1\n"],
    // Glob ==, =, != with quote escaping and extglob.
    ["[[ hello == h* ]]; echo $?", "0\n"],
    ["[[ hello = h* ]]; echo $?", "0\n"],
    ["[[ hello != h* ]]; echo $?", "1\n"],
    ["[[ world != h* ]]; echo $?", "0\n"],
    ['[[ hello == "h*" ]]; echo $?', "1\n"],
    ["[[ 'h*' == 'h*' ]]; echo $?", "0\n"],
    ["[[ a == !(b) ]]; echo $?", "0\n"],
    ["[[ b == !(b) ]]; echo $?", "1\n"],
    ['[[ a == "!(b)" ]]; echo $?', "1\n"],
    ["[[ aaab == +(a)b ]]; echo $?", "0\n"],
    // Regex =~ backslash escapes and invalid syntax.
    ['[[ "axb" =~ a\\.b ]]; echo $?', "1\n"],
    ['[[ "a.b" =~ a\\.b ]]; echo $?', "0\n"],
    ['[[ "a(b" =~ a\\(b ]]; echo $?', "0\n"],
    ['[[ "a b" =~ a\\ b ]]; echo $?', "0\n"],
    // Arithmetic evaluation for integer ops in [[ ]], plain ints in [.
    ["x=5; [[ x -eq 5 ]]; echo $?", "0\n"],
    ["[[ 1+1 -eq 2 ]]; echo $?", "0\n"],
    ["x=3; [[ x*2 -ne 5 && x+1 -lt 5 && x -le 3 && x+1 -gt 3 && x -ge 3 ]]; echo $?", "0\n"],
    ["[ 1+1 -eq 2 ]; echo $?", "1\n"],
    ["x=5; [ x -eq 5 ]; echo $?", "1\n"],
  ];
  for (const [script, want] of cases) {
    const r = await b.exec(script);
    assert.equal(r.stderr, "", script);
    assert.equal(r.stdout, want, script);
  }
  assert.equal((await b.exec('[[ abc =~ "(" ]]; echo $?')).stdout, "1\n");
  assert.equal((await b.exec('[[ "a(b" =~ "(" ]]; echo $?')).stdout, "0\n");
  const badRe = await b.exec("br='^(a)b\\1$'; [[ aba =~ $br ]]");
  assert.equal(badRe.exitCode, 2);
  assert.notEqual(badRe.stderr, "");
});

test("[[ =~ ]] charges regex matching against maxWorkUnits", async () => {
  const hay = "a".repeat(64_000);
  const cheap = bash({ env: { HAY: hay }, executionLimits: { maxWorkUnits: 200 } });
  const r0 = await cheap.exec("[[ $HAY =~ ^b ]]");
  assert.equal(r0.exitCode, 1);
  assert.equal(r0.stderr, "");

  const tight = bash({ env: { HAY: hay }, executionLimits: { maxWorkUnits: 200 } });
  const r = await tight.exec("[[ $HAY =~ (a+)+b ]]");
  assert.equal(r.exitCode, 126);
  assert.match(r.stderr, /aggregate work limit exceeded/);
});

test("[ / test handles -a/-o operands, POSIX 1..4 arg rules, and precedence", async () => {
  const b = bash({ fs: await seedTree(new InMemoryFs()) });
  const cases = [
    ["[ -z -a -o -n x ]; echo $?", "0\n"],
    ["[ a = -a -a b = b ]; echo $?", "1\n"],
    ["[ -n x -a -z -o -a -n y ]; echo $?", "1\n"],
    ["[ -a = -a -a b = b ]; echo $?", "0\n"],
    ["[ -a /d -a -f /f ]; echo $?", "0\n"],
    ["[ -n -a -a -n -o ]; echo $?", "0\n"],
    ["[ ! a = b ]; echo $?", "0\n"],
    ['[ ! "" -o x ]; echo $?', "1\n"],
    ["[ \\( -z -a \\) ]; echo $?", "1\n"],
    ['[ -n x -o -z y -a "" ]; echo $?', "0\n"],
    ["[ ! -n x -o -n y ]; echo $?", "0\n"],
  ];
  for (const [script, want] of cases) {
    const r = await b.exec(script);
    assert.equal(r.stderr, "", script);
    assert.equal(r.stdout, want, script);
  }
});

test("[[ ]] RHS command substitutions (including host-mount cat) and arithmetic errors", async () => {
  const hostFs = new InMemoryFs();
  await hostFs.writeFile("/pat", "h*\n");
  await hostFs.writeFile("/re", "^h\n");
  await hostFs.writeFile("/lit", "hello\n");
  const mounted = bash({
    fs: new MountableFs({ mounts: [{ mountPoint: "/m", filesystem: hostFs }] }),
  });

  const substCases = [
    ['[[ hello == "$(echo hello)" ]]; echo $?', "0\n"],
    ["[[ hello == $(echo 'h*') ]]; echo $?", "0\n"],
    ['[[ hello == "$(echo \'h*\')" ]]; echo $?', "1\n"],
    ['[[ \'h*\' == "$(echo \'h*\')" ]]; echo $?', "0\n"],
    ["[[ hello != $(echo 'h*') ]]; echo $?", "1\n"],
    ["[[ world != $(echo 'h*') ]]; echo $?", "0\n"],
    ["[[ hello =~ $(echo '^h') ]]; echo $?", "0\n"],
    ['[[ hello =~ "$(echo \'^h\')" ]]; echo $?', "1\n"],
    ['[[ \'^h\' =~ "$(echo \'^h\')" ]]; echo $?', "0\n"],
    ["[[ world =~ $(echo '^h') ]]; echo $?", "1\n"],
    ["[[ hello == $(echo 'h*')$(echo 'o') ]]; echo $?", "0\n"],
    ["[[ hello == $(cat /m/pat) ]]; echo $?", "0\n"],
    ['[[ hello == "$(cat /m/pat)" ]]; echo $?', "1\n"],
    ['[[ hello == "$(cat /m/lit)" ]]; echo $?', "0\n"],
    ["[[ hello =~ $(cat /m/re) ]]; echo $?", "0\n"],
    ["[[ world =~ $(cat /m/re) ]]; echo $?", "1\n"],
  ];
  for (const [script, want] of substCases) {
    const r = await mounted.exec(script);
    assert.equal(r.stderr, "", script);
    assert.equal(r.stdout, want, script);
  }

  for (const script of [
    "[[ $((1+)) -eq 1 ]]",
    "[[ 1 -eq $((1+)) ]]",
    "[[ -d $((1+)) ]]",
    "[[ $((1+)) ]]",
    "[[ hello == $((1+)) ]]",
    "[[ hello =~ $((1+)) ]]",
  ]) {
    const r = await mounted.exec(script);
    assert.equal(r.exitCode, 1, script);
    assert.notEqual(r.stderr, "", script);
  }
  const cont = await mounted.exec("[[ $((1+)) -eq 1 ]]; echo $?");
  assert.equal(cont.exitCode, 0);
  assert.equal(cont.stdout, "1\n");
  assert.notEqual(cont.stderr, "");
});
