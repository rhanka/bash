import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { companionCommands, getCompanionCommandNames, prefixCommands } from "../packages/bash-companion/src/index.js";
import { bytesToLatin1, latin1ToBytes, parseDuration, parseSize } from "../packages/bash-companion/src/shared/bytes.js";
import { parseProcStatus } from "../packages/bash-companion/src/shared/proc.js";
import { shellQuote } from "../packages/bash-companion/src/shared/wrap.js";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const SRC_DIR = join(ROOT, "packages/bash-companion/src");

function listJsFiles(dir) {
  const files = [];
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) files.push(...listJsFiles(full));
    else if (entry.endsWith(".js")) files.push(full);
  }
  return files;
}

test("descriptors are lazy, untrusted, and filterable", async () => {
  assert.deepEqual(getCompanionCommandNames(), [
    "nice", "nohup", "ionice", "setsid",
    "cmp", "realpath", "unlink", "install", "dd", "xxd", "shuf", "sha512sum", "bc", "zstd", "unzstd", "zstdcat", "unzip", "patch",
    "pgrep", "ps", "df", "uptime", "id", "nproc", "pkill", "free",
  ]);
  for (const cmd of companionCommands()) {
    assert.equal(cmd.trusted, false);
    assert.equal(typeof cmd.load, "function");
    assert.equal("execute" in cmd, false);
  }
  assert.deepEqual(prefixCommands({ include: ["nice", "setsid"] }).map((c) => c.name), ["nice", "setsid"]);
  assert.deepEqual(prefixCommands({ exclude: ["nohup"] }).map((c) => c.name), ["nice", "ionice", "setsid"]);
  const eager = prefixCommands({ include: ["nice"], eager: true });
  assert.equal(eager[0].trusted, false);
  assert.equal(typeof eager[0].execute, "function");
});

test("lazy load is deferred until first execution and works with registerCommand", async () => {
  const [nice] = companionCommands({ include: ["nice"] });
  let loads = 0;
  const spied = {
    name: nice.name,
    trusted: nice.trusted,
    load: async () => {
      loads++;
      return nice.load();
    },
  };
  const b = new Bash();
  b.registerCommand(spied);
  assert.equal((await b.exec("echo untouched")).stdout, "untouched\n");
  assert.equal(loads, 0);
  assert.equal((await b.exec("nice -n 5 echo loaded")).stdout, "loaded\n");
  assert.equal(loads, 1);
});

test("registering companion commands enforces trusted: false and disables execSync", async () => {
  const b = new Bash({ customCommands: companionCommands() });
  assert.throws(() => b.execSync("echo hi"), { name: "AsyncCapabilityError" });
  const r = await b.exec("nice echo hi");
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, "hi\n");
  const [nice] = companionCommands({ include: ["nice"] });
  let sawFrozen = false;
  let sawNoAssign = false;
  const b2 = new Bash({
    customCommands: [{
      name: nice.name,
      trusted: nice.trusted,
      load: async () => {
        const inner = await nice.load();
        return {
          ...inner,
          execute: async (args, ctx) => {
            sawNoAssign = ctx.assignShellVariable === undefined;
            try { ctx.env.set("X", "1"); } catch (e) { sawFrozen = e instanceof TypeError; }
            return inner.execute(args, ctx);
          },
        };
      },
    }],
  });
  assert.equal((await b2.exec("nice echo ok")).exitCode, 0);
  assert.equal(sawFrozen, true);
  assert.equal(sawNoAssign, true);
});

test("companion src has zero node:* imports", () => {
  const files = listJsFiles(SRC_DIR);
  assert.ok(files.length >= 6);
  for (const file of files) {
    const src = readFileSync(file, "utf8");
    assert.doesNotMatch(src, /from\s+["']node:|import\(["']node:|require\(["']node:/, file);
  }
});

test("shared helpers parse sizes, durations, proc status, quoting, and bytes", () => {
  assert.equal(parseSize("512"), 512);
  assert.equal(parseSize("2K"), 2048);
  assert.equal(parseSize("3kB"), 3000);
  assert.equal(parseSize("1b"), 512);
  assert.equal(parseSize("bad"), null);
  assert.equal(parseDuration("1.5m"), 90);
  assert.equal(parseDuration("-1s"), null);
  assert.deepEqual(
    parseProcStatus("Pid:\t42\nPPid:\t7\nUid:\t1001\t1001\t1001\t1001\nGid:\t1002\t1002\t1002\t1002\n"),
    { pid: 42, ppid: 7, uid: 1001, gid: 1002 },
  );
  assert.equal(shellQuote("plain_word-1.txt"), "plain_word-1.txt");
  assert.equal(shellQuote("a'b c"), "'a'\\''b c'");
  const raw = new Uint8Array([0, 127, 128, 255]);
  assert.deepEqual(latin1ToBytes(bytesToLatin1(raw)), raw);
});

test("companion src imports nothing from the kernel and touches no size budget", () => {
  const files = listJsFiles(SRC_DIR);
  assert.ok(files.length >= 6);
  for (const file of files) {
    const src = readFileSync(file, "utf8");
    // No import specifier may reach kernel/ or dist/js/kernel, directly or via a
    // package subpath: the companion must stay independent of the kernel bytes.
    assert.doesNotMatch(src, /from\s+["'][^"']*(kernel|dist\/js)[^"']*["']/, file);
    assert.doesNotMatch(src, /import\(\s*["'][^"']*(kernel|dist\/js)[^"']*["']\s*\)/, file);
    assert.doesNotMatch(src, /require\(\s*["'][^"']*(kernel|dist\/js)[^"']*["']\s*\)/, file);
    assert.doesNotMatch(src, /size-budget/, file);
  }
  // The size budget lists shipped artefacts only; the companion adds no entry.
  const budget = readFileSync(join(ROOT, "size-budget.json"), "utf8");
  assert.doesNotMatch(budget, /bash-companion/);
});

test("the built package loads and runs a trivial script with the companion registered", async () => {
  const b = new Bash({ customCommands: companionCommands() });
  const r = await b.exec("echo hello");
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, "hello\n");
  assert.equal(r.stderr, "");
  const n = await b.exec("nice -n 5 echo world");
  assert.equal(n.exitCode, 0);
  assert.equal(n.stdout, "world\n");
});
