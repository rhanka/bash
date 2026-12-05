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
    // Empty path is always false on all three forms.
    const empty = await b.exec('test -d ""; echo -n "$? "; [ -e "" ]; echo -n "$? "; [[ -d "" ]]; echo $?');
    assert.equal(empty.stdout, "1 1 1\n", label);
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
  ];
  for (const [script, want] of cases) {
    assert.equal((await b.exec(script)).stdout, want, script);
  }
});
