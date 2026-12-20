// Docs lot: runs the host-program wrapper example of docs/host-programs.md against a harmless
// host program (node -e) and checks output, exit code, stdin, the argument allow-list, the
// output cap, abort handling and the not-found case. Zero third-party dependencies.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { Bash, defineCommand } from "../dist/js/index.js";
import { repoRoot, scratch } from "./helpers.mjs";

// --- begin mirror of docs/host-programs.md (the drift test below keeps the two identical) ---
const ALLOWED_FLAGS = new Set(["-e", "--input-type=module"]);

function hostNode(hostRoot) {
  return defineCommand("host-node", async (args, ctx) => {
    for (const a of args) {
      if (a.startsWith("-") && !ALLOWED_FLAGS.has(a)) {
        return { stdout: "", stderr: `host-node: argument not allowed: ${a}\n`, exitCode: 2 };
      }
    }
    if (ctx.cwd.split("/").includes("..")) {
      return { stdout: "", stderr: "host-node: cwd escapes the virtual root\n", exitCode: 2 };
    }
    const maxOut = Math.min(ctx.limits.maxOutputSize, 1 << 20);
    return await new Promise((resolve) => {
      const child = spawn(process.execPath, args, {
        cwd: hostRoot + ctx.cwd,
        env: { PATH: process.env.PATH ?? "" },
        stdio: ["pipe", "pipe", "pipe"],
        signal: ctx.signal,
      });
      let stdout = "";
      let stderr = "";
      let truncated = false;
      child.stdout.setEncoding("utf8");
      child.stderr.setEncoding("utf8");
      child.stdout.on("data", (d) => {
        if (stdout.length + d.length > maxOut) { truncated = true; child.kill("SIGKILL"); }
        else stdout += d;
      });
      child.stderr.on("data", (d) => {
        if (stderr.length + d.length > maxOut) { truncated = true; child.kill("SIGKILL"); }
        else stderr += d;
      });
      child.stdin.on("error", () => {});
      child.on("error", (err) => {
        resolve({ stdout, stderr: stderr + `host-node: ${err.message}\n`, exitCode: 127 });
      });
      child.on("close", (code) => {
        if (truncated) stderr += "host-node: output limit exceeded\n";
        resolve({ stdout, stderr, exitCode: truncated ? 126 : code ?? 1 });
      });
      child.stdin.end(ctx.stdin);
    });
  });
}
// --- end mirror ---

const hostRoot = scratch("docs-host");
mkdirSync(join(hostRoot, "work"), { recursive: true });

const newShell = (options = {}) =>
  new Bash({ cwd: "/work", customCommands: [hostNode(hostRoot)], ...options });

test("output, exit code and cwd mapping of an exposed host program", async () => {
  const b = newShell();
  const r = await b.exec("host-node -e \"console.log('hello')\"");
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, "hello\n");
  assert.equal(r.stderr, "");
  const cwd = await b.exec("host-node -e \"console.log(process.cwd())\"");
  assert.equal(cwd.exitCode, 0);
  assert.equal(cwd.stdout, join(hostRoot, "work") + "\n");
});

test("exit code and stderr of the host program are propagated", async () => {
  const b = newShell();
  const r = await b.exec("host-node -e \"console.error('oops'); process.exit(3)\"");
  assert.equal(r.exitCode, 3);
  assert.equal(r.stderr, "oops\n");
  const or = await b.exec("host-node -e \"process.exit(3)\" || echo recovered");
  assert.equal(or.exitCode, 0);
  assert.equal(or.stdout, "recovered\n");
});

test("stdin of the shell reaches the host program", async () => {
  const b = newShell();
  const r = await b.exec("echo piped | host-node -e \"process.stdin.pipe(process.stdout)\"");
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, "piped\n");
});

test("arguments outside the allow-list are refused before spawn", async () => {
  const b = newShell();
  const r = await b.exec("host-node -p 1+1");
  assert.equal(r.exitCode, 2);
  assert.equal(r.stdout, "");
  assert.equal(r.stderr, "host-node: argument not allowed: -p\n");
});

test("a program that was never exposed is not found", async () => {
  const b = newShell();
  const r = await b.exec("npm --version");
  assert.equal(r.exitCode, 127);
  assert.equal(r.stdout, "");
  assert.equal(r.stderr, "bash: npm: command not found\n");
});

test("the output cap comes from ctx.limits", async () => {
  const b = newShell({ executionLimits: { maxOutputSize: 64 } });
  const r = await b.exec("host-node -e \"console.log('x'.repeat(200))\"");
  assert.equal(r.exitCode, 126);
  assert.match(r.stderr, /output limit exceeded/);
  assert.ok(r.stdout.length <= 64, `stdout over cap: ${r.stdout.length}`);
});

test("aborting the execution kills the host child", async () => {
  const b = newShell();
  const ac = new AbortController();
  const pending = b.exec("host-node -e \"setTimeout(() => console.log('late'), 30000)\"", {
    signal: ac.signal,
  });
  setTimeout(() => ac.abort(), 100);
  const r = await pending;
  assert.equal(r.exitCode, 124);
  assert.equal(r.stdout, "");
});

test("the guide and this test carry the same wrapper source", () => {
  const doc = readFileSync(join(repoRoot, "docs", "host-programs.md"), "utf8");
  assert.ok(doc.includes(hostNode.toString()), "docs/host-programs.md drifted from the test");
  assert.ok(doc.includes(`const ALLOWED_FLAGS = new Set(["-e", "--input-type=module"]);`));
});
