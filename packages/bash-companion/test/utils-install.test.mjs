import { test } from "node:test";
import assert from "node:assert/strict";
import { makeBash } from "./helpers.mjs";
const ITRY = "Try 'install --help' for more information.\n";
async function fresh() {
  const b = makeBash({ files: { "src.txt": "hello\n", "src2.txt": "world\n", "destdir/.keep": "" } });
  await b.fs.rm("/home/user/destdir/.keep").catch(() => {});
  return b;
}
const modeOf = async (b, p) => (await b.fs.stat(p)).mode & 0o777;
const read = (b, p) => b.fs.readFile("/home/user/" + p);
test("install copies with default 0755, -m modes, multi, -t, -T, -D, -d -m", async () => {
  for (const [cmd, want] of [
    ["install src.txt out.txt", 0o755], ["install -m 0700 src.txt out.txt", 0o700],
    ["install -m 755 src.txt out.txt", 0o755], ["install -m u+rwx,go+rx src.txt out.txt", 0o755],
    ["install -m go-w src.txt out.txt", 0],
  ]) {
    const b = await fresh();
    assert.deepEqual(await b.exec(cmd).then((r) => [r.exitCode, r.stdout, r.stderr]), [0, "", ""], cmd);
    assert.equal(await read(b, "out.txt"), "hello\n", cmd);
    assert.equal(await modeOf(b, "/home/user/out.txt"), want, cmd);
  }
  for (const bad of ["xyz", "888"]) {
    const b = await fresh();
    const r = await b.exec(`install -m ${bad} src.txt out.txt`);
    assert.deepEqual([r.exitCode, r.stderr], [1, `install: invalid mode '${bad}'\n`], bad);
    assert.equal(await b.fs.exists("/home/user/out.txt"), false, bad);
  }
  for (const [cmd, checks] of [
    ["install src.txt src2.txt destdir", [["destdir/src.txt", "hello\n"], ["destdir/src2.txt", "world\n"]]],
    ["install -t destdir src.txt", [["destdir/src.txt", "hello\n"]]],
    ["install -D -t newdir src.txt", [["newdir/src.txt", "hello\n"]]],
    ["install -T src.txt out.txt", [["out.txt", "hello\n"]]],
    ["install -D src.txt deep/d/out.txt", [["deep/d/out.txt", "hello\n"]]],
  ]) {
    const b = await fresh();
    assert.equal((await b.exec(cmd)).exitCode, 0, cmd);
    for (const [p, want] of checks) assert.equal(await read(b, p), want, cmd);
  }
  for (const [cmd, dir, want, parentWant] of [
    ["install -d newdir/sub", "newdir/sub", 0o755, 0o755],
    ["install -d -m 0700 p1/c1", "p1/c1", 0o700, 0o755],
    ["install -d -m 0700 destdir", "destdir", 0o700, null],
  ]) {
    const b = await fresh();
    assert.equal((await b.exec(cmd)).exitCode, 0, cmd);
    assert.equal((await b.fs.stat("/home/user/" + dir)).isDirectory, true, cmd);
    assert.equal(await modeOf(b, "/home/user/" + dir), want, cmd);
    if (parentWant !== null) assert.equal(await modeOf(b, "/home/user/" + dir.split("/")[0]), parentWant, cmd);
  }
});
test("install errors, empty pathnames, -v stdout, -C, -o/-g/-p, --help/--version", async () => {
  for (const [cmd, stderr] of [
    ["install nope.txt out.txt", "install: cannot stat 'nope.txt': No such file or directory\n"],
    ["install", "install: missing file operand\n" + ITRY],
    ["install src.txt", "install: missing destination file operand after 'src.txt'\n" + ITRY],
    ["install destdir out.txt", "install: omitting directory 'destdir'\n"],
    ["install src.txt src.txt", "install: 'src.txt' and '/home/user/src.txt' are the same file\n"],
    ["install -T src.txt destdir", "install: cannot overwrite directory 'destdir' with non-directory\n"],
    ["install -t newdir src.txt", "install: failed to access 'newdir': No such file or directory\n"],
    ["install -t src.txt src2.txt", "install: failed to access 'src.txt': Not a directory\n"],
    ["install -t destdir -T src.txt", "install: cannot combine --target-directory (-t) and --no-target-directory (-T)\n"],
    ["install src.txt noexist/out", "install: cannot create regular file 'noexist/out': No such file or directory\n"],
    ["install '' out.txt", "install: cannot stat '': No such file or directory\n"],
    ["install src.txt ''", "install: cannot create regular file '': No such file or directory\n"],
    ["install -d ''", "install: cannot create directory '': No such file or directory\n"],
    ["install -t '' src.txt", "install: failed to access '': No such file or directory\n"],
    ["install --bad src.txt out.txt", "install: unrecognized option '--bad'\n" + ITRY],
  ]) {
    const b = await fresh();
    assert.deepEqual(await b.exec(cmd).then((r) => [r.exitCode, r.stdout, r.stderr]), [1, "", stderr], cmd);
    assert.equal(await b.fs.exists("/home/user/out.txt"), false, cmd);
  }
  const b = await fresh();
  assert.deepEqual(await b.exec("install -v src.txt out.txt").then((r) => [r.exitCode, r.stdout, r.stderr]),
    [0, "'src.txt' -> 'out.txt'\n", ""]);
  assert.deepEqual(await b.exec("install -v -d newdir/sub").then((r) => [r.exitCode, r.stdout, r.stderr]),
    [0, "install: creating directory 'newdir'\ninstall: creating directory 'newdir/sub'\n", ""]);
  assert.deepEqual(await b.exec("install -v src.txt nope.txt destdir").then((r) => [r.exitCode, r.stdout, r.stderr]),
    [1, "'src.txt' -> 'destdir/src.txt'\n", "install: cannot stat 'nope.txt': No such file or directory\n"]);
  await b.fs.chmod("/home/user/out.txt", 0o700);
  assert.deepEqual(await b.exec("install -C -v src.txt out.txt").then((r) => [r.exitCode, r.stdout, r.stderr]),
    [0, "removed 'out.txt'\n'src.txt' -> 'out.txt'\n", ""]);
  assert.equal(await modeOf(b, "/home/user/out.txt"), 0o755);
  assert.deepEqual(await b.exec("install -C -v src.txt out.txt").then((r) => [r.exitCode, r.stdout]), [0, ""]);
  await b.exec("install -C src2.txt out.txt");
  assert.equal(await read(b, "out.txt"), "world\n");
  for (const cmd of ["install -o root -g root src.txt o1", "install -p src.txt o2", "install --help"]) {
    assert.equal((await b.exec(cmd)).exitCode, 0, cmd);
  }
  assert.match((await b.exec("install --version")).stdout, /^install /);
});
