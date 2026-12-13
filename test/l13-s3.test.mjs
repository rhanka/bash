// L13 S3: the divergences recorded in test/parity/exclusions.json are asserted here against our
// behaviour, the parity replay asserting the reference snapshots of the strict cases.
import assert from "node:assert/strict";
import { test } from "node:test";
import { bash } from "./kt.mjs";

const FILES = {
  "/w/a.txt": "one\ntwo\nthree\n",
  "/w/b.txt": "x\ny\n",
  "/w/c.txt": "no-newline",
  "/w/n.txt": "w a\u0000b\n",
};
const sh = () => bash({ files: { ...FILES }, cwd: "/w" });

async function run(script, expect) {
  const b = sh();
  const r = await b.exec(script);
  assert.equal(r.stdout, expect.out ?? "", `${script}: stdout`);
  assert.equal(r.stderr, expect.err ?? "", `${script}: stderr`);
  assert.equal(r.exitCode, expect.code ?? 0, `${script}: status`);
  for (const [path, want] of Object.entries(expect.files ?? {})) {
    const got = await b.fs.readFileBuffer(path);
    assert.equal(new TextDecoder().decode(got), want, `${script}: ${path}`);
  }
  return b;
}

test("P-L13-9 -i commits the current file and stops at q", async () => {
  await run("sed -i q a.txt b.txt; cat a.txt b.txt", {
    out: "one\nx\ny\n",
    files: { "/w/a.txt": "one\n", "/w/b.txt": "x\ny\n" },
  });
});

test("P-L13-11 -i keeps the file mode", async () => {
  await run("chmod 600 a.txt; sed -i p a.txt; stat -c %a a.txt", {
    out: "600\n",
    files: { "/w/a.txt": "one\none\ntwo\ntwo\nthree\nthree\n" },
  });
});

test("P-L13-12 -iSUFFIX writes the original bytes to the backup", async () => {
  await run("sed -i.bak 's/o/0/' a.txt; cat a.txt a.txt.bak", {
    out: "0ne\ntw0\nthree\none\ntwo\nthree\n",
    files: { "/w/a.txt": "0ne\ntw0\nthree\n", "/w/a.txt.bak": "one\ntwo\nthree\n" },
  });
  await run("sed -i.orig 's/o/0/' b.txt; cat b.txt b.txt.orig", {
    out: "x\ny\nx\ny\n",
    files: { "/w/b.txt.orig": "x\ny\n" },
  });
});

test("§5.6 -i edits each operand on its own, in order", async () => {
  await run("sed -i '$d' a.txt b.txt; cat a.txt b.txt", { out: "one\ntwo\nx\n" });
  await run("sed -i '$a END' a.txt b.txt; cat a.txt b.txt", {
    out: "one\ntwo\nthree\nEND\nx\ny\nEND\n",
  });
  await run("sed -i p a.txt; cat a.txt", { out: "one\none\ntwo\ntwo\nthree\nthree\n" });
  await run("sed -i 's/o/0/' c.txt; cat c.txt", { out: "n0-newline", files: { "/w/c.txt": "n0-newline" } });
  await run("sed -i p; echo $?", {
    out: "1\n",
    err: "sed: -i requires at least one file argument\n",
  });
  await run("sed -i p nope.txt a.txt; echo $?; cat a.txt", {
    out: "1\none\none\ntwo\ntwo\nthree\nthree\n",
    err: "sed: nope.txt: No such file or directory\n",
  });
  await run("sed -i p .; echo $?", { out: "1\n", err: "sed: .: No such file or directory\n" });
  await run("printf 'z\\n' | sed -i p a.txt -; echo $?; cat a.txt", {
    out: "0\none\none\ntwo\ntwo\nthree\nthree\n",
  });
});

test("§5.6 -i replaces a symbolic link and leaves its target alone", async () => {
  const b = sh();
  await b.fs.symlink("/w/a.txt", "/w/link");
  const r = await b.exec("sed -i 's/o/0/' link; cat link; cat a.txt");
  assert.equal(r.stdout, "0ne\ntw0\nthree\none\ntwo\nthree\n");
  assert.equal((await b.fs.lstat("/w/link")).isSymbolicLink, false);
});

test("P-L13-14 w destinations are created after the inputs are read", async () => {
  await run("echo z > o; sed -n '/zz/w o' a.txt; cat o", { out: "", files: { "/w/o": "" } });
  await run("sed 'w a.txt' a.txt; cat a.txt", { out: "one\ntwo\nthree\none\ntwo\nthree\n" });
  await run("sed -n 'w /nodir/x' a.txt; echo $?", {
    out: "1\n",
    err: "sed: couldn't open file /nodir/x: No such file or directory\n",
  });
  await run("sed -f n.txt a.txt; echo $?; cat a.txt", {
    out: "1\none\ntwo\nthree\n",
    err: "sed: couldn't open file a\u0000b: No such file or directory\n",
  });
  await run("sed -i -e 'w ./a.txt' -e 's/o/0/' a.txt; cat a.txt", { out: "one\ntwo\nthree\n" });
  await run("echo z > o; sed -ni '/zz/w o' a.txt; cat o", { out: "" });
});

test("P-L13-15 w and W reach the standard streams", async () => {
  await run("sed -n 'w /dev/stdout' a.txt", { out: "one\ntwo\nthree\n" });
  await run("sed 'w /dev/stdout' a.txt", { out: "one\none\ntwo\ntwo\nthree\nthree\n" });
  await run("sed -n 'W /dev/stderr' a.txt", { err: "one\ntwo\nthree\n" });
});

test("P-L13-23 a missing w name is a no-op", async () => {
  const b = await run("sed w a.txt", { out: "one\ntwo\nthree\n" });
  assert.equal((await b.fs.lstat("/w")).isDirectory, true);
  await run("sed 'w' a.txt", { out: "one\ntwo\nthree\n" });
});

test("§5.5 w, W and s///w share one buffer per destination", async () => {
  await run("sed 'w o' a.txt; cat o", { out: "one\ntwo\nthree\none\ntwo\nthree\n" });
  await run("printf '1w o\\n2w o\\n' > f; sed -f f a.txt; cat o", { out: "one\ntwo\nthree\none\ntwo\n" });
  await run("sed 'N;W o' a.txt; cat o", { out: "one\ntwo\nthree\none\n" });
  await run("sed -n 'w o;p' a.txt; cat o", { out: "one\ntwo\nthree\none\ntwo\nthree\n" });
});

test("P-L13-20 R reads one line per cycle and never a phantom one", async () => {
  await run("sed 'R b.txt' a.txt", { out: "one\nx\ntwo\ny\nthree\n" });
  await run("sed '1R b.txt' a.txt", { out: "one\nx\ntwo\nthree\n" });
  await run("printf 'p\\nq' > h; sed 'R h' a.txt", { out: "one\np\ntwo\nq\nthree\n" });
  await run("sed -e 'R b.txt' -e 'R b.txt' a.txt", { out: "one\nx\ny\ntwo\nthree\n" });
});

test("P-L13-16 r of an empty or missing file adds nothing", async () => {
  await run(": > e; sed 'r e' a.txt", { out: "one\ntwo\nthree\n" });
  await run("sed 'r b.txt' a.txt", { out: "one\nx\ny\ntwo\nx\ny\nthree\nx\ny\n" });
  await run("sed 'R e' a.txt", { out: "one\ntwo\nthree\n" });
  await run("sed 'r nope' a.txt", { out: "one\ntwo\nthree\n" });
});

test("P-L13-21 s///w writes only a replaced pattern space", async () => {
  await run("sed -n 's/o/0/w o' a.txt; cat o", { out: "0ne\ntw0\n", files: { "/w/o": "0ne\ntw0\n" } });
  await run("sed -n -e 's/one/1/w o' -e 's/two/2/w o' a.txt; cat o", { out: "1\n2\n" });
  await run("sed -i 's/o/0/w o' a.txt; cat a.txt o", {
    out: "0ne\ntw0\nthree\n0ne\ntw0\n",
    files: { "/w/a.txt": "0ne\ntw0\nthree\n" },
  });
});

test("P-L13-19 F writes the operand path, or - for standard input", async () => {
  await run("sed -n F a.txt b.txt", { out: "a.txt\na.txt\na.txt\nb.txt\nb.txt\n" });
  await run("echo x | sed -n F", { out: "-\n" });
  await run("sed 'F' a.txt", { out: "a.txt\none\na.txt\ntwo\na.txt\nthree\n" });
  await run("sed -i F a.txt; cat a.txt", { out: "a.txt\none\na.txt\ntwo\na.txt\nthree\n" });
});

test("P-L13-22 v and its version text do nothing", async () => {
  await run("sed v a.txt", { out: "one\ntwo\nthree\n" });
  await run("sed 'v 4.2' b.txt", { out: "x\ny\n" });
  await run("sed 'v x' a.txt", { out: "one\ntwo\nthree\n" });
  await run("sed 'e echo hi' a.txt", {
    err: "sed: e command (shell execution) is not supported in sandboxed environment\n",
    code: 1,
  });
});

test("S3 coverage ids of the new flags and commands", async () => {
  const hits = [];
  const b = bash({ files: { ...FILES }, cwd: "/w", coverage: { hit: (f) => hits.push(f) } });
  const r = await b.exec("sed -n -i -e 'r b.txt' -e 'R b.txt' -e 'w o' -e 'W o' -e v -e F -e p a.txt");
  assert.equal(r.exitCode, 0);
  const seen = new Set(hits);
  for (const id of [
    "cmd:flag:sed:-n",
    "cmd:flag:sed:-i",
    "cmd:flag:sed:-e",
    "sed:cmd:readFile",
    "sed:cmd:readFileLine",
    "sed:cmd:writeFile",
    "sed:cmd:writeFirstLine",
    "sed:cmd:version",
    "sed:cmd:printFilename",
    "sed:cmd:print",
  ]) {
    assert.ok(seen.has(id), `${id} not covered`);
  }
});
