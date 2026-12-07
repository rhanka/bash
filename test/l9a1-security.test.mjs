// L9a-1 gate 9: default-deny sandbox, typed operand diagnostics (S7), and empty/NUL pre-VFS rejection.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, InMemoryFs } from "@sentropic/bash";

test("default Bash grants nothing and reports typed operand names without resolved/host paths", async () => {
  const bash = new Bash();
  for (const op of ["/etc/passwd", "../../etc/passwd", "./nope/../missing.txt"]) {
    const r = await bash.exec(`grep root '${op}'`);
    assert.equal(r.exitCode, 2, op);
    assert.equal(r.stdout, "");
    assert.equal(r.stderr, `grep: ${op}: No such file or directory\n`);
  }
});

test("empty and NUL-containing paths fail before VfsAccess and never reach a host mount", async () => {
  const touched = [];
  const ram = new InMemoryFs({ "/m/a.txt": "foo\n" });
  const fs = {
    async stat(p) { if (p !== "/bin" && p !== "/usr/bin" && !p.startsWith("/bin/") && !p.startsWith("/usr/bin/")) touched.push(`stat:${p}`); return ram.stat(p); },
    async lstat(p) { touched.push(`lstat:${p}`); return ram.lstat(p); },
    async readdirWithFileTypes(p) { touched.push(`readdir:${p}`); return ram.readdirWithFileTypes(p); },
    async readFileBuffer(p) { touched.push(`read:${p}`); return ram.readFileBuffer(p); },
  };
  const bash = new Bash({ cwd: "/m", fs });
  for (const script of [
    "grep foo ''",
    "grep -f '' /m/a.txt",
    "grep foo $'a\\0b'",
    "grep -f $'a\\0b' /m/a.txt",
  ]) {
    const r = await bash.exec(script);
    assert.equal(r.exitCode, 2, script);
    assert.equal(r.stdout, "");
    assert.match(r.stderr, /^grep: .*: No such file or directory\n$/);
  }
  assert.deepEqual(touched, []);
});
