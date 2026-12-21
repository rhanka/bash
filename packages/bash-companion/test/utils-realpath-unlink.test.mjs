import { test } from "node:test";
import assert from "node:assert/strict";
import { makeBash } from "./helpers.mjs";
const RTRY = "Try 'realpath --help' for more information.\n";
const UTRY = "Try 'unlink --help' for more information.\n";
async function rpBash() {
  const b = makeBash({ files: { "a.txt": "hello\n", "sub/deep.txt": "x", "realdir/f.txt": "y", u1: "x" } });
  for (const [target, link] of [
    ["a.txt", "link1"], ["missing_target", "dangling"], ["dangling", "d2"], ["nodir/missing", "ddeep"],
    ["loop2", "loop1"], ["loop1", "loop2"], ["realdir", "dirlink"], ["sub", "sublink"],
  ]) await b.fs.symlink(target, "/home/user/" + link);
  return b;
}
const RP_CASES = [
  ["realpath a.txt", 0, "/home/user/a.txt\n", ""], ["realpath ./a.txt", 0, "/home/user/a.txt\n", ""],
  ["realpath sub/../a.txt", 0, "/home/user/a.txt\n", ""], ["realpath link1", 0, "/home/user/a.txt\n", ""],
  ["realpath dirlink/f.txt", 0, "/home/user/realdir/f.txt\n", ""], ["realpath -s link1", 0, "/home/user/link1\n", ""],
  ["realpath sub/", 0, "/home/user/sub\n", ""], ["realpath /", 0, "/\n", ""],
  ["realpath a.txt sub/deep.txt", 0, "/home/user/a.txt\n/home/user/sub/deep.txt\n", ""],
  ["realpath nope.txt", 0, "/home/user/nope.txt\n", ""], ["realpath sub/nope", 0, "/home/user/sub/nope\n", ""],
  ["realpath dangling", 0, "/home/user/missing_target\n", ""], ["realpath d2", 0, "/home/user/missing_target\n", ""],
  ["realpath ddeep", 1, "", "realpath: ddeep: No such file or directory\n"],
  ["realpath nodir/f", 1, "", "realpath: nodir/f: No such file or directory\n"],
  ["realpath -e nope.txt", 1, "", "realpath: nope.txt: No such file or directory\n"],
  ["realpath -e sub/nope", 1, "", "realpath: sub/nope: No such file or directory\n"],
  ["realpath -e a.txt", 0, "/home/user/a.txt\n", ""], ["realpath -m nope.txt", 0, "/home/user/nope.txt\n", ""],
  ["realpath -m deep/x/y", 0, "/home/user/deep/x/y\n", ""], ["realpath -m loop1", 0, "/home/user/loop1\n", ""],
  ["realpath -m sub/../newdir/f", 0, "/home/user/newdir/f\n", ""],
  ["realpath -s sub/../a.txt", 0, "/home/user/a.txt\n", ""], ["realpath -s loop1", 0, "/home/user/loop1\n", ""],
  ["realpath -s nodir/f", 0, "/home/user/nodir/f\n", ""],
  ["realpath -s -e nodir/f", 1, "", "realpath: nodir/f: No such file or directory\n"],
  ["realpath loop1", 1, "", "realpath: loop1: Too many levels of symbolic links\n"],
  ["realpath -q nope.txt", 0, "/home/user/nope.txt\n", ""], ["realpath -q -e nope.txt", 1, "", ""],
  ["realpath --relative-to=/home/user a.txt", 0, "a.txt\n", ""],
  ["realpath --relative-to=/home/user/sub a.txt", 0, "../a.txt\n", ""],
  ["realpath --relative-base=sub sub/deep.txt", 0, "deep.txt\n", ""],
  ["realpath --relative-base=sub realdir/f.txt", 0, "/home/user/realdir/f.txt\n", ""],
  ["realpath --relative-base=sub --relative-to=realdir sub/deep.txt", 0, "/home/user/sub/deep.txt\n", ""],
  ["realpath --relative-base=sublink sub/deep.txt", 0, "deep.txt\n", ""],
  ["realpath -e --relative-to=nodir a.txt", 1, "", "realpath: nodir: No such file or directory\n"],
  ["realpath -s --relative-to=dirlink dirlink/x", 0, "x\n", ""],
  ["realpath --relative-to=/home a.txt", 0, "user/a.txt\n", ""],
  ["realpath --relative-to=/nope/sub a.txt", 1, "", "realpath: /nope/sub: No such file or directory\n"],
  ["realpath -m --relative-to=/home/user deep/x", 0, "deep/x\n", ""],
  ["realpath -m --relative-to=/tmp --relative-base=/tmp /home/user/a.txt", 0, "/home/user/a.txt\n", ""],
  ["realpath -m --relative-to=/home/user --relative-base=/home/user a.txt", 0, "a.txt\n", ""],
  ["realpath -m --relative-to=/home/user --relative-base=/home/user /other/x", 0, "/other/x\n", ""],
  ["realpath ''", 1, "", "realpath: '': No such file or directory\n"],
  ["realpath -m ''", 1, "", "realpath: '': No such file or directory\n"],
  ["realpath --relative-to= a.txt", 1, "", "realpath: '': No such file or directory\n"],
  ["realpath --relative-base= a.txt", 1, "", "realpath: '': No such file or directory\n"],
  ["realpath -z a.txt sub/deep.txt", 0, "/home/user/a.txt\0/home/user/sub/deep.txt\0", ""],
  ["realpath", 1, "", "realpath: missing operand\n" + RTRY],
  ["realpath -e", 1, "", "realpath: missing operand\n" + RTRY],
  ["realpath --bad", 1, "", "realpath: unrecognized option '--bad'\n" + RTRY],
];
test("realpath resolves modes -e/-m/-s, dangling, loops, --relative-to/-base, -z and errors", async () => {
  const b = await rpBash();
  for (const [cmd, rc, out, err] of RP_CASES) {
    assert.deepEqual(await b.exec(cmd).then((r) => [r.exitCode, r.stdout, r.stderr]), [rc, out, err], cmd);
  }
  assert.equal((await b.exec("realpath --help")).exitCode, 0);
  assert.match((await b.exec("realpath --version")).stdout, /^realpath /);
});
test("unlink removes one file, refuses dirs/empty, keeps symlink targets", async () => {
  const b = await rpBash();
  await b.fs.symlink("a.txt", "/home/user/ulink");
  assert.deepEqual(await b.exec("unlink u1").then((r) => [r.exitCode, r.stdout, r.stderr]), [0, "", ""]);
  assert.equal(await b.fs.exists("/home/user/u1"), false);
  for (const [cmd, stderr] of [
    ["unlink u1", "unlink: cannot unlink 'u1': No such file or directory\n"],
    ["unlink sub", "unlink: cannot unlink 'sub': Is a directory\n"],
    ["unlink nope", "unlink: cannot unlink 'nope': No such file or directory\n"],
    ["unlink ''", "unlink: cannot unlink '': No such file or directory\n"],
    ["unlink", "unlink: missing operand\n" + UTRY],
    ["unlink a.txt sub/deep.txt", "unlink: extra operand 'sub/deep.txt'\n" + UTRY],
    ["unlink --bad", "unlink: unrecognized option '--bad'\n" + UTRY],
  ]) assert.deepEqual(await b.exec(cmd).then((r) => [r.exitCode, r.stdout, r.stderr]), [1, "", stderr], cmd);
  assert.equal((await b.exec("unlink ulink")).exitCode, 0);
  assert.equal(await b.fs.exists("/home/user/a.txt"), true);
  assert.equal((await b.exec("unlink --help")).exitCode, 0);
  assert.match((await b.exec("unlink --version")).stdout, /^unlink /);
});
