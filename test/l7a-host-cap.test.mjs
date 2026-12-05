// L7a host quota (spec/lots/L7a.md §5.2.2, §5.3, §5.4.3): chunked writes above 1 MiB that cannot fit
// `maxTotalBytes` leave the prior bytes; lazy providers stay retryable; caps hold behind a mount.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Bash, InMemoryFs, MountableFs } from "../host/index.js";
import { Instance } from "../host/core/instance.js";
import { internal, module } from "./kt.mjs";

const MIB = 1 << 20;
const CAP = 1.5 * MIB;
const fill = (n, byte) => new Uint8Array(n).fill(byte);

test("a chunked write, sync write or append above the cap leaves the prior bytes", async () => {
  const fs = new InMemoryFs(undefined, { maxTotalBytes: CAP });
  await fs.writeFile("/f", "prior");
  await assert.rejects(fs.writeFile("/f", fill(2 * MIB, 65)), { code: "ENOSPC" });
  assert.equal(await fs.readFile("/f"), "prior");
  assert.throws(() => fs.writeFileSync("/f", fill(2 * MIB, 66)), { code: "ENOSPC" });
  assert.equal(await fs.readFile("/f"), "prior");
  await assert.rejects(fs.appendFile("/f", fill(2 * MIB, 67)), { code: "ENOSPC" });
  assert.equal(await fs.readFile("/f"), "prior");
  await assert.rejects(fs.writeFile("/new", fill(2 * MIB, 68)), { code: "ENOSPC" });
  assert.equal(await fs.exists("/new"), false);
});

test("chunked writes keep the cap exact: an overwrite credits the old bytes, an append fills to the byte", async () => {
  const fs = new InMemoryFs(undefined, { maxTotalBytes: CAP });
  await fs.writeFile("/f", "prior");
  await fs.writeFile("/g", fill(1.2 * MIB | 0, 1));
  await fs.writeFile("/g", fill(1.4 * MIB | 0, 2));
  await fs.appendFile("/g", fill(CAP - 5 - (1.4 * MIB | 0), 3));
  assert.equal((await fs.stat("/g")).size, CAP - 5);
  await assert.rejects(fs.appendFile("/g", "x"), { code: "ENOSPC" });
  assert.equal((await fs.readFileBuffer("/g")).at(-1), 3);
});

test("a lazy provider above the cap gives ENOSPC on each read, keeps the stub and runs again", async () => {
  let calls = 0;
  const fs = new InMemoryFs(undefined, { maxTotalBytes: CAP });
  fs.writeFileLazy("/lazy", () => (calls++, fill(2 * MIB, 69)));
  await assert.rejects(fs.readFile("/lazy"), { code: "ENOSPC" });
  await assert.rejects(fs.readFileBuffer("/lazy"), { code: "ENOSPC" });
  assert.equal(calls, 2);
  fs.writeFileLazy("/lazy", () => "small");
  assert.equal(await fs.readFile("/lazy"), "small");
});

test("a rejected provider leaves the stub; the next read calls it again", async () => {
  let calls = 0;
  const fs = new InMemoryFs({ "/p": async () => { if (calls++ === 0) throw new Error("boom"); return "ok"; } });
  await assert.rejects(fs.readFile("/p"), /boom/);
  assert.equal(await fs.readFile("/p"), "ok");
  assert.equal(calls, 2);
  fs.writeFileLazy("/n", () => 42);
  await assert.rejects(fs.readFile("/n"), { code: "ENOSPC" });
  fs.writeFileLazy("/u", () => null);
  await assert.rejects(fs.readFile("/u"), TypeError);
});

test("the base64 and latin1 quota preflight charges the encoded string length (spec 5.3)", async () => {
  const fs = new InMemoryFs(undefined, { maxTotalBytes: 2 });
  await assert.rejects(fs.writeFile("/y", "Y Q = =", "base64"), { code: "ENOSPC" });
  await assert.rejects(fs.writeFile("/l", "é😀", "latin1"), { code: "ENOSPC" });
  await fs.writeFile("/ok", "YQ==", "base64");
  assert.equal(await fs.readFile("/ok"), "a");
});

test("the base64 preflight stays linear on long whitespace runs", async () => {
  const fs = new InMemoryFs();
  for (const text of ["A" + " ".repeat(200_000) + "A", "QQ==" + " \n".repeat(100_000)]) {
    const started = performance.now();
    await fs.writeFile("/w", text, "base64");
    const ms = performance.now() - started;
    assert.ok(ms < 1000, `${ms.toFixed(1)} ms for ${text.length} characters`);
  }
  assert.equal(await fs.readFile("/w"), "A");
});

test("options carrying hooks stay public: the cap holds", async () => {
  const fs = new InMemoryFs(undefined, { hooks: {}, maxTotalBytes: 3 });
  await assert.rejects(fs.writeFile("/f", "1234"), { code: "ENOSPC" });
});

test("__proto__ and constructor are ordinary guest paths", async () => {
  const fs = new InMemoryFs({ "/__proto__/a": "1", "/constructor": () => "2" });
  assert.deepEqual(await fs.readdir("/"), ["__proto__", "constructor"]);
  assert.equal(await fs.readFile("/__proto__/a"), "1");
  assert.equal(await fs.readFile("/constructor"), "2");
  const m = new MountableFs({ mounts: [{ mountPoint: "/__proto__", filesystem: new InMemoryFs({ "/x": "3" }) }] });
  assert.equal(await m.readFile("/__proto__/x"), "3");
  assert.deepEqual(m.getAllPaths().filter((p) => p.startsWith("/__")), ["/__proto__", "/__proto__/x"]);
});

test("a cap holds behind a MountableFs mount, standalone and inside Bash", async () => {
  const capped = new InMemoryFs(undefined, { maxTotalBytes: 4 });
  const m = new MountableFs({ mounts: [{ mountPoint: "/m", filesystem: capped }] });
  await assert.rejects(m.writeFile("/m/f", "12345"), { code: "ENOSPC" });
  await m.writeFile("/base", "12345");
  const r = await new Bash({ fs: m, cwd: "/" }).exec("echo 1234567 > /m/g; echo rc=$?; echo 12 > /m/h; cat /m/h");
  assert.equal(r.stdout, "rc=1\n12\n");
  assert.equal(r.stderr, "bash: /m/g: cannot write file\n");
});

test("a failed vfs.create consumes its cap: the next create has none", () => {
  const { engine } = new Instance(module, internal());
  assert.throws(() => engine.Vfs.create(1n << 20n, 3n));
  engine.configure(64n << 20n);
  const vfs = engine.Vfs.create(1n << 20n);
  const r = vfs.op({ tag: "write-file", val: { path: new TextEncoder().encode("/f"), data: new Uint8Array(10), offset: 0n, truncate: true } });
  assert.equal(r.tag, "ok");
});
