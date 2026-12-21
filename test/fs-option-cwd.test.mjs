import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { Bash, InMemoryFs, OverlayFs, ReadWriteFs } from "../host/index.js";
import { scratch } from "./helpers.mjs";

const FILES = {
  "/workspace/README.md": "# hi\n",
  "/workspace/notes.md": "notes\n",
  "/workspace/src/app.js": "console.log(1);\n",
  "/workspace/alt/src": "not a dir\n",
};

async function withFixture(run) {
  const root = scratch("test-fs-option-cwd");
  try {
    mkdirSync(join(root, "src"), { recursive: true });
    mkdirSync(join(root, "alt"), { recursive: true });
    writeFileSync(join(root, "README.md"), "# hi\n");
    writeFileSync(join(root, "notes.md"), "notes\n");
    writeFileSync(join(root, "src", "app.js"), "console.log(1);\n");
    writeFileSync(join(root, "alt", "src"), "not a dir\n");
    symlinkSync("src", join(root, "link-src"));
    return await run(root);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

async function runCoreChecks(makeBash, base, checkSymlink = false) {
  const run = (cmd) => makeBash().exec(cmd);
  const sep = base === "/" ? "" : base;
  const eq = async (cmd, code, out, err = "") => {
    const r = await run(cmd);
    assert.deepEqual([r.exitCode, r.stdout, r.stderr], [code, out, err], cmd);
  };
  await eq("cd src && pwd", 0, `${sep}/src\n`);
  await eq("mkdir -p foo && cd foo && pwd", 0, `${sep}/foo\n`);
  await eq('cd src && echo "$PWD|$OLDPWD" && cd - && echo "$PWD|$OLDPWD"', 0, `${sep}/src|${base}\n${base}\n${base}|${sep}/src\n`);
  await eq(`CDPATH=/nonexistent:${sep}/alt:${base} cd src && pwd`, 0, `${sep}/src\n${sep}/src\n`);
  await eq("cd missing", 1, "", "bash: cd: missing: No such file or directory\n");
  await eq("cd README.md", 1, "", "bash: cd: README.md: Not a directory\n");
  await eq("cd src && cd - >/dev/null && pwd", 0, `${base}\n`);
  if (checkSymlink) await eq("cd -P link-src && pwd", 0, `${sep}/src\n`);
  await eq("pushd src >/dev/null && pwd && popd >/dev/null && pwd", 0, `${sep}/src\n${base}\n`);
  await eq("pushd missing", 1, "", "bash: pushd: missing: No such file or directory\n");
  await eq("pushd README.md", 1, "", "bash: pushd: README.md: Not a directory\n");
  await eq("echo ./*.md", 0, "./README.md ./notes.md\n");
  await eq("echo ./src/*", 0, "./src/app.js\n");
  await eq("cd src && echo ../*.md", 0, "../README.md ../notes.md\n");
  await eq("echo src/../*.md", 0, "src/../README.md src/../notes.md\n");
  await eq("echo src/./*", 0, "src/./app.js\n");
  await eq("echo missing/../*.md", 0, "missing/../*.md\n"); // Known divergence V111 (matches GNU bash; just-bash expands lexically)
  await eq("echo README.md/../*.md", 0, "README.md/../*.md\n"); // Known divergence V111 (matches GNU bash; just-bash expands lexically)
  await eq(`CDPATH=:${base} cd src && pwd`, 0, `${sep}/src\n`); // Known divergence V112 (matches GNU bash; just-bash prints on empty CDPATH entry)
  await eq(`echo *.md && echo ${sep}/*.md`, 0, `README.md notes.md\n${sep}/README.md ${sep}/notes.md\n`);
  await eq('echo "$(cd src && pwd)|$(echo ./*.md)"', 0, `${sep}/src|./README.md ./notes.md\n`);
  await eq("[ -d /tmp ] && echo yes || echo no", 0, "no\n");
  await eq("[ -d /home/user ] && echo yes || echo no", 0, "no\n");
  const ls = await run("ls -t ./*.md");
  assert.deepEqual([ls.exitCode, ls.stderr, ls.stdout.trim().split("\n").sort()], [0, "", ["./README.md", "./notes.md"]]);
  const mk = await run("mktemp -d");
  assert.deepEqual([mk.exitCode, mk.stderr], [1, "mktemp: failed to create directory via template 'tmp.XXXXXXXXXX': No such file or directory\n"]);
  const mkp = await run(`mktemp -d -p ${sep}/src`);
  assert.equal(mkp.exitCode, 0);
  assert.match(mkp.stdout, new RegExp(`^${sep}/src/tmp\\.[A-Za-z0-9_]{10}\n$`));
}

test("fs-option-cwd: files + cwd", () => runCoreChecks(() => new Bash({ files: FILES, cwd: "/workspace" }), "/workspace"));

test("fs-option-cwd: InMemoryFs (separate) + cwd", () => runCoreChecks(
  () => new Bash({ fs: new InMemoryFs(FILES), cwd: "/workspace" }), "/workspace",
));

test("fs-option-cwd: InMemoryFs (shared) + cwd", () => runCoreChecks(
  () => new Bash({ fs: new InMemoryFs(FILES), cwd: "/workspace", isolation: "shared" }), "/workspace",
));

test("fs-option-cwd: InMemoryFs symlink cd -P", async () => {
  const fs = new InMemoryFs({ "/workspace/src/app.js": "1\n" });
  await fs.symlink("src", "/workspace/link-src");
  const r = await new Bash({ fs, cwd: "/workspace" }).exec("cd -P link-src && pwd");
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "/workspace/src\n", ""]);
});

test("fs-option-cwd: OverlayFs + cwd", () => withFixture((root) => runCoreChecks(
  () => new Bash({ fs: new OverlayFs({ root, mountPoint: "/workspace", allowSymlinks: true }), cwd: "/workspace" }), "/workspace", true,
)));

test("fs-option-cwd: ReadWriteFs + cwd", () => withFixture((root) => runCoreChecks(
  () => new Bash({ fs: new ReadWriteFs({ root, allowSymlinks: true }), cwd: "/" }), "/", true,
)));

test("fs-option-cwd: OverlayFs edges (closed stdout, globstar, loop, overlay layer)", () => withFixture(async (root) => {
  const b = new Bash({ fs: new OverlayFs({ root, mountPoint: "/workspace" }), cwd: "/workspace" });
  // Known divergence V23 (matches GNU bash; just-bash exits 0 silently on closed stdout).
  const closed = await b.exec("cd src && cd - >&-");
  assert.equal(closed.exitCode, 1);
  assert.match(closed.stderr, /cd: write error/);
  assert.equal((await b.exec("shopt -s globstar && echo ./**/*.js")).stdout, "./src/app.js\n");
  assert.equal((await b.exec("i=0; while [ $i -lt 300 ]; do i=$((i+1)); done; cd src && echo ../*.md")).stdout, "../README.md ../notes.md\n");
  assert.equal((await b.exec("cd /workspace && mkdir -p nd && echo x > nd/a.md && cd nd && echo ./*.md")).stdout, "./a.md\n");
}));

test("fs-option-cwd: OverlayFs and InMemoryFs without cwd keep default layout", () => withFixture(async (root) => {
  for (const fs of [new OverlayFs({ root, mountPoint: "/workspace" }), new InMemoryFs(FILES)]) {
    const b = new Bash({ fs });
    assert.equal((await b.exec("pwd; [ -d /tmp ] && [ -d /home/user ] && echo ok")).stdout, "/home/user\nok\n");
    const mk = await b.exec("mktemp -d");
    assert.equal(mk.exitCode, 0);
    assert.match(mk.stdout, /^\/tmp\/tmp\.[A-Za-z0-9_]{10}\n$/);
    assert.equal((await b.exec("cd /workspace && echo ./*.md")).stdout, "./README.md ./notes.md\n");
  }
}));
