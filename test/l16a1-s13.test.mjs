import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Bash, InMemoryFs, T, enc, internal, module } from "./kt.mjs";
import { Instance } from "../host/core/instance.js";

const binary = Uint8Array.from({ length: 517 }, (_, i) => i);
const shell = (files, executionLimits) => new Bash({ cwd: "/", files, executionLimits });
const ok = (r, stdout = "") => assert.deepEqual([r.exitCode, r.stderr, r.stdout], [0, "", stdout]);
const limited = (r, key) => assert.deepEqual([r.exitCode, r.stderr, r.stdout],
  [126, "bash: " + key + " exceeded\n", ""]);

async function archive(codec, files = { "/f": binary }, names = "f") {
  const bash = shell(files);
  ok(await bash.exec(`tar -c${codec}f a ${names}`));
  return bash.fs.readFileBuffer("/a");
}

test("tar checks physical entries, padded length and payload on both paths", async () => {
  const files = { "/f": binary, "/g": "G" };
  const a = await archive("", files, "f g");
  assert.equal(a.length, 3584);
  for (const [key, exact] of Object.entries({
    maxArchiveBytes: a.length, maxArchiveEntries: 2, maxArchiveEntryBytes: binary.length,
  })) {
    for (const [input, command, stdout] of [
      [files, "tar -cf a f g", ""], [{ "/a": a }, "tar -tf a g", "g\n"],
    ]) {
      ok(await shell(input, { [key]: exact }).exec(command), stdout);
      limited(await shell(input, { [key]: exact - 1 }).exec(command), key);
    }
  }
});

test("tar bounds both compressed directions and rejects expansion before extracting", async () => {
  for (const codec of ["z", "j"]) {
    const a = await archive(codec);
    const key = "maxArchiveCompressedBytes";
    const files = { "/a": a };
    ok(await shell(files, { [key]: a.length }).exec("tar -tf a"), "f\n");
    limited(await shell(files, { [key]: a.length - 1 }).exec("tar -tf a"), key);
    const bash = shell(files, { maxArchiveBytes: 2559 });
    limited(await bash.exec("tar -xf a"), "maxArchiveBytes");
    assert.equal(await bash.fs.exists("/f"), false);
    const create = `touch -d '2000-01-01T00:00:00Z' f; tar -c${codec}f a f`;
    const fixed = shell({ "/f": binary });
    ok(await fixed.exec(create));
    const n = (await fixed.fs.readFileBuffer("/a")).length;
    ok(await shell({ "/f": binary }, { [key]: n }).exec(create));
    limited(await shell({ "/f": binary }, { [key]: n - 1 }).exec(create), key);
  }
});

test("one-unit tar polls preserve binary streams and duplicate records", async () => {
  let pauses = 0;
  const bash = new Bash(T({ cwd: "/", files: { "/f": binary } }, {
    onEngine({ Fiber }) {
      const run = Fiber.prototype.run;
      Fiber.prototype.run = function () {
        const step = run.call(this, 1n);
        if (step.tag === "out-of-fuel") pauses++;
        return step;
      };
    },
  }));
  for (const codec of ["", "j", "z"]) {
    const r = await bash.exec(`tar -c${codec}f - f f | tar -xOf - | base64`);
    assert.equal(r.exitCode, 0, r.stderr);
    assert.equal(r.stderr, "");
    assert.deepEqual(Buffer.from(r.stdout, "base64"), Buffer.concat([binary, binary]));
  }
  assert.ok(pauses > 100);
});

test("case 40 interoperates with the recorded BZh9 stream", async () => {
  const fixture = type => JSON.parse(readFileSync(
    new URL(`./cases/l16a1-s11/40-bzip-vector.${type}.json`, import.meta.url)));
  const { files, steps } = fixture("case");
  const reference = Buffer.from(fixture("snap").steps[0].stdout, "base64");
  const result = await shell(files).exec(steps[0].script);
  assert.deepEqual([result.exitCode, result.stderr], [0, ""]);
  const encoded = Buffer.from(result.stdout, "base64");
  // Section 4.3 pins the framing and member, allowing different Huffman groups.
  // V106 excludes only byte equality. Compare the verbose metadata as well.
  const expected = await shell({ "/a": reference }).exec("tar -tvf a");
  assert.equal(expected.exitCode, 0);
  ok(await shell({ "/a": encoded }).exec("tar -tvf a"), expected.stdout);
  assert.deepEqual(encoded.subarray(0, 14), reference.subarray(0, 14));
  for (const a of [reference, encoded]) {
    ok(await shell({ "/a": a }).exec("tar -tf a && tar -xOf a f"), "f\n" + files["/f"]);
    const corrupt = Buffer.from(a);
    corrupt[10] ^= 1;
    const bad = await shell({ "/a": corrupt }).exec("tar -xOf a f");
    assert.deepEqual([bad.exitCode, bad.stdout], [2, ""]);
  }
});

test("a suspended archive read can be cancelled without retaining its buffers", () => {
  const { engine } = new Instance(module, internal());
  engine.configure(2048n * 65_536n);
  const vfs = engine.Vfs.create(10_000_000n);
  vfs.mountHost(enc("/host"), 1);
  const sh = engine.Shell.create(vfs, {
    limits: { profile: "micro", overrides: [] }, grants: { customCommands: true, hostFs: true },
    customCommands: [], env: [], cwd: undefined, defaultLayout: false, trace: false, coverage: false,
  });
  const before = engine.usage().used;
  const fiber = engine.Fiber.spawn(sh, undefined, {
    script: enc("tar -tf /host/a --exclude=" + "x".repeat(20_000)),
    args: [], env: [], replaceEnv: false, rawScript: false,
  });
  assert.equal(fiber.run(1_000_000n).tag, "host-call");
  assert.ok(engine.usage().used - before > 20_000n);
  assert.equal(fiber.cancel("aborted").status, "aborted");
  assert.ok(engine.usage().used - before < 10_000n);
});

test("tar resumes mounted archive I/O and refuses unconfined extraction", async () => {
  const ram = new InMemoryFs({ "/f": binary });
  const writes = [];
  const fs = {
    stat: ram.stat.bind(ram), lstat: ram.lstat.bind(ram),
    readFileBuffer: ram.readFileBuffer.bind(ram),
    async writeFile(path, bytes) { writes.push(path); return ram.writeFile(path, bytes); },
    async appendFile(path, bytes) { writes.push(path); return ram.appendFile(path, bytes); },
  };
  const bash = new Bash({ cwd: "/", fs });
  ok(await bash.exec("tar -cf a f && tar -tf a"), "f\n");
  assert.ok(writes.length > 1);
  writes.length = 0;
  const r = await bash.exec("tar -xf a");
  assert.equal(r.exitCode, 2);
  assert.deepEqual(writes, []);
  assert.doesNotMatch(r.stderr, /\/host/);
});

test("compressed updates and corrupt reads leave destinations untouched", async () => {
  for (const codec of ["z", "j"]) {
    const a = await archive(codec);
    const bash = shell({ "/a": a, "/bad": a.slice(0, -4), "/f": "old" });
    assert.equal((await bash.exec("tar -uf a f")).exitCode, 2);
    assert.deepEqual(await bash.fs.readFileBuffer("/a"), a);
    assert.equal((await bash.exec("tar -xf bad")).exitCode, 2);
    assert.equal(await bash.fs.readFile("/f"), "old");
  }
});

test("tar validates names and entry types before stripping or writing", async () => {
  const base = await archive("");
  for (const [name, kind] of [["../f", "0"], ["/f", "0"], ["C:/f", "0"], ["d/f", "2"], ["d/f", "6"]]) {
    const a = Buffer.from(base);
    a.fill(0, 0, 100);
    a.write(name);
    a.write(kind, 156);
    a.fill(32, 148, 156);
    const sum = a.subarray(0, 512).reduce((x, y) => x + y, 0);
    a.write(sum.toString(8).padStart(6, "0") + "\0", 148);
    const bash = shell({ "/a": a, "/f": "old" });
    if (name === "../f" || name === "/f") {
      ok(await bash.exec("tar -tf a"), name + "\n");
      if (name === "../f") {
        const stream = await bash.exec("tar -xOf a");
        assert.deepEqual([stream.exitCode, stream.stdout], [2, ""]);
      }
    }
    const r = await bash.exec("tar -xPf a --strip=1");
    assert.equal(r.exitCode, 2, name);
    assert.equal(await bash.fs.readFile("/f"), "old");
  }
});

test("tar refuses stdio changes before reading even a valid archive", async () => {
  const bash = shell({ "/x": "X" });
  ok(await bash.exec("tar -cf t x"));
  for (const [op, verb] of [["r", "append to"], ["u", "update"]]) {
    const r = await bash.exec(`tar -${op}f - x < t > out`);
    assert.deepEqual([r.exitCode, r.stderr, r.stdout], [2, `tar: Cannot ${verb} stdin/stdout\n`, ""]);
    assert.equal((await bash.fs.readFileBuffer("/out")).length, 0);
  }
});

test("tar distinguishes codec failures from invalid decoded tar records", async () => {
  const gzip = await archive("z");
  const bash = shell({
    "/plain": "plain", "/short": gzip.slice(0, -1), "/junk": Buffer.concat([gzip, Buffer.of(1)]),
    "/bz": "BZh9", "/level": "BZh0",
  });
  for (const [flags, file, message] of [
    ["tz", "plain", "Decompression failed: "],
    ["xOz", "short", "Decompression failed: "],
    ["tz", "junk", "Decompression failed: "],
    ["tj", "plain", "Not bzip data: bad magic"],
    ["tj", "level", "Not bzip data: level out of range"],
    ["tj", "bz", "Invalid tar archive format"],
  ]) {
    const r = await bash.exec(`tar -${flags}f ${file}`);
    assert.deepEqual([r.exitCode, r.stdout, r.stderr], [2, "", `tar: ${message}\n`], file);
  }
  for (const flag of ["-J", "--zstd"]) {
    const create = await bash.exec(`tar ${flag} -cf t plain`);
    const read = await bash.exec(`tar ${flag} -tf plain`);
    assert.equal(read.exitCode, 2);
    assert.match(read.stderr, /^tar: (xz|zstd) compression requires /);
    assert.equal(create.stderr, read.stderr.replace("tar: ", "tar: error creating archive: "));
  }
});

test("tar creates missing -C parents only on a confined write", async () => {
  const bash = shell({ "/x": "X" });
  ok(await bash.exec("tar -cf t x; tar -xf t -C new/out; cat new/out/x"), "X");
  ok(await bash.exec("ln -s new link"));
  assert.equal((await bash.exec("tar -xf t -C link/nested")).exitCode, 2);
  assert.equal(await bash.fs.exists("/new/nested"), false);
  const missing = await bash.exec("tar -xf absent -C new/out");
  assert.equal(missing.stderr, "tar: absent: Cannot open: No such file or directory\n");
});

test("tar lists verbatim operands and streams absolute members without writing", async () => {
  const bash = shell({ "/d/a": "A", "/x": "X", "/names": "/d/a\n" });
  for (const names of ["/d/a", "-T names"]) {
    ok(await bash.exec(`tar -cf t ${names} && tar -tf t`), "/d/a\n");
    for (const filter of ["/d/a", "d/a"]) {
      ok(await bash.exec(`tar -xOf t ${filter}`), "A");
    }
    assert.equal((await bash.exec("tar -xPf t --strip=1")).exitCode, 2);
    assert.equal(await bash.fs.exists("/a"), false);
  }
  ok(await bash.exec("cd d && tar -cf t ../x && tar -tf t"), "../x\n");
  assert.equal((await bash.exec("cd /d && tar -xf t --strip=1")).exitCode, 2);
  assert.equal(await bash.fs.exists("/d/x"), false);
});
