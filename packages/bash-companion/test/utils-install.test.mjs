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
test("install copies with default mode 0755 and -m octal/symbolic modes", async () => {
  const cases = [
    ["install src.txt out.txt", 0o755],
    ["install -m 0700 src.txt out.txt", 0o700],
    ["install -m 755 src.txt out.txt", 0o755],
    ["install -m u+rwx,go+rx src.txt out.txt", 0o755],
    ["install -m go-w src.txt out.txt", 0],
  ];
  for (const [cmdline, want] of cases) {
    const b = await fresh();
    const r = await b.exec(cmdline);
    assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "", ""], cmdline);
    assert.equal(await read(b, "out.txt"), "hello\n", cmdline);
    assert.equal(await modeOf(b, "/home/user/out.txt"), want, cmdline);
  }
});
test("install -m rejects invalid modes without creating the destination", async () => {
  for (const bad of ["xyz", "888"]) {
    const b = await fresh();
    const r = await b.exec(`install -m ${bad} src.txt out.txt`);
    assert.deepEqual([r.exitCode, r.stderr], [1, `install: invalid mode '${bad}'\n`], bad);
    assert.equal(await b.fs.exists("/home/user/out.txt"), false, bad);
  }
});
test("install target selection: multiple sources, -t, -T, -D", async () => {
  const copies = [
    ["install src.txt src2.txt destdir", [["destdir/src.txt", "hello\n"], ["destdir/src2.txt", "world\n"]]],
    ["install -t destdir src.txt", [["destdir/src.txt", "hello\n"]]],
    ["install -D -t newdir src.txt", [["newdir/src.txt", "hello\n"]]],
    ["install -T src.txt out.txt", [["out.txt", "hello\n"]]],
    ["install -D src.txt deep/d/out.txt", [["deep/d/out.txt", "hello\n"]]],
  ];
  for (const [cmdline, checks] of copies) {
    const b = await fresh();
    assert.equal((await b.exec(cmdline)).exitCode, 0, cmdline);
    for (const [p, want] of checks) assert.equal(await read(b, p), want, cmdline);
  }
  const b = await fresh();
  const noT = await b.exec("install -T src.txt destdir");
  assert.deepEqual([noT.exitCode, noT.stderr], [1, "install: cannot overwrite directory 'destdir' with non-directory\n"]);
});
test("install -d creates directories with mode", async () => {
  const cases = [
    ["install -d newdir/sub", "newdir/sub", 0o755],
    ["install -d -m 0700 newdir", "newdir", 0o700],
    ["install -d destdir", "destdir", null],
  ];
  for (const [cmdline, dir, want] of cases) {
    const b = await fresh();
    assert.equal((await b.exec(cmdline)).exitCode, 0, cmdline);
    assert.equal((await b.fs.stat("/home/user/" + dir)).isDirectory, true, cmdline);
    if (want !== null) assert.equal(await modeOf(b, "/home/user/" + dir), want, cmdline);
  }
});
test("install error paths exit 1 with GNU diagnostics", async () => {
  const cases = [
    ["install nope.txt out.txt", "install: cannot stat 'nope.txt': No such file or directory\n"],
    ["install", "install: missing file operand\n" + ITRY],
    ["install src.txt", "install: missing destination file operand after 'src.txt'\n" + ITRY],
    ["install destdir out.txt", "install: omitting directory 'destdir'\n"],
    ["install src.txt src.txt", "install: 'src.txt' and '/home/user/src.txt' are the same file\n"],
    ["install --bad src.txt out.txt", "install: unrecognized option '--bad'\n" + ITRY],
  ];
  for (const [cmdline, stderr] of cases) {
    const b = await fresh();
    const r = await b.exec(cmdline);
    assert.deepEqual([r.exitCode, r.stdout, r.stderr], [1, "", stderr], cmdline);
    assert.equal(await b.fs.exists("/home/user/out.txt"), false, cmdline);
  }
});
test("install -v logs to stderr", async () => {
  let b = await fresh();
  const copy = await b.exec("install -v src.txt out.txt");
  assert.deepEqual([copy.exitCode, copy.stdout, copy.stderr], [0, "'src.txt' -> 'out.txt'\n", ""]);
  b = await fresh();
  const mkdir = await b.exec("install -v -d newdir/sub");
  assert.deepEqual([mkdir.exitCode, mkdir.stdout],
    [0, "install: creating directory 'newdir'\ninstall: creating directory 'newdir/sub'\n"]);
});
test("install -C compares content and still applies the mode", async () => {
  let b = await fresh();
  await b.fs.writeFile("/home/user/out.txt", "hello\n");
  await b.fs.chmod("/home/user/out.txt", 0o700);
  assert.equal((await b.exec("install -C src.txt out.txt")).exitCode, 0);
  assert.equal(await modeOf(b, "/home/user/out.txt"), 0o755);
  b = await fresh();
  await b.fs.writeFile("/home/user/out.txt", "hello\n");
  assert.equal((await b.exec("install -C src2.txt out.txt")).exitCode, 0);
  assert.equal(await read(b, "out.txt"), "world\n");
  b = await fresh();
  assert.equal((await b.exec("install -C src.txt out.txt")).exitCode, 0);
  assert.equal(await read(b, "out.txt"), "hello\n");
});
test("install accepts -o/-g/-p and --help/--version", async () => {
  for (const cmdline of ["install -o root -g root src.txt out.txt", "install -p src.txt out.txt"]) {
    const b = await fresh();
    assert.equal((await b.exec(cmdline)).exitCode, 0, cmdline);
    assert.equal(await read(b, "out.txt"), "hello\n", cmdline);
  }
  const b = await fresh();
  assert.equal((await b.exec("install --help")).exitCode, 0);
  assert.match((await b.exec("install --version")).stdout, /^install /);
});
