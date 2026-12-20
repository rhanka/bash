// Docs lot: runs the host-program wrapper example of docs/host-programs.md against a harmless
// host program (node -e) and checks output, exit code, stdin, the argument allow-list, cwd
// containment, the shared output byte cap, abort handling and the not-found case. Zero
// third-party dependencies.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve, sep } from "node:path";
import { Bash, defineCommand } from "../dist/js/index.js";
import { repoRoot, scratch } from "./helpers.mjs";

// --- begin mirror of docs/host-programs.md (the drift test below keeps the two identical) ---
// Maps the virtual cwd into hostRoot, rejecting anything that escapes it.
function resolveChildCwd(hostRoot, cwd) {
  if (!cwd.startsWith("/") || cwd.split("/").includes("..")) return null;
  const root = resolve(hostRoot);
  const target = resolve(root, "." + cwd);
  if (target !== root && !target.startsWith(root + sep)) return null;
  return target;
}

function hostNode(hostRoot) {
  return defineCommand("host-node", async (args, ctx) => {
    // Positional policy: exactly `-e <script>`, nothing else. `-e` must lead the arguments
    // and the script must not look like a flag: node executes the first non-flag argument
    // as a script file, so `host-node <file> -e` would run <file> and ignore `-e`.
    if (args.length !== 2 || args[0] !== "-e" || args[1].startsWith("-")) {
      return { stdout: "", stderr: `host-node: arguments not allowed: ${args.join(" ")}\n`, exitCode: 2 };
    }
    const childCwd = resolveChildCwd(hostRoot, ctx.cwd);
    if (childCwd === null) {
      return { stdout: "", stderr: "host-node: cwd escapes the host root\n", exitCode: 2 };
    }
    if (ctx.signal?.aborted) {
      return { stdout: "", stderr: "host-node: execution aborted\n", exitCode: 124 };
    }
    const maxBytes = Math.min(ctx.limits.maxOutputSize, 1 << 20);
    return await new Promise((resolve) => {
      const child = spawn(process.execPath, args, {
        cwd: childCwd,
        env: { PATH: process.env.PATH ?? "" },
        stdio: ["pipe", "pipe", "pipe"],
        signal: ctx.signal,
        killSignal: "SIGKILL",
      });
      let stdout = "";
      let stderr = "";
      let bytes = 0;
      let truncated = false;
      // One shared UTF-8 byte counter for stdout + stderr; no setEncoding, so chunks are Buffers.
      const onData = (channel) => (chunk) => {
        if (truncated) return;
        bytes += Buffer.byteLength(chunk);
        if (bytes > maxBytes) {
          truncated = true;
          child.kill("SIGKILL");
          child.stdout.destroy();
          child.stderr.destroy();
          return;
        }
        if (channel === "stdout") stdout += chunk;
        else stderr += chunk;
      };
      child.stdout.on("data", onData("stdout"));
      child.stderr.on("data", onData("stderr"));
      child.stdin.on("error", () => {});
      child.on("error", (err) => {
        resolve({ stdout, stderr: stderr + `host-node: ${err.message}\n`, exitCode: 127 });
      });
      child.on("close", (code) => {
        if (truncated) stderr += "host-node: output limit exceeded\n";
        resolve({ stdout, stderr, exitCode: truncated ? 126 : code ?? 1 });
      });
      // ctx.stdin is a latin1 byte string: pass the encoding through, do not re-encode as UTF-8.
      child.stdin.end(ctx.stdin, "latin1");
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

test("stdin of the shell reaches the host program byte for byte", async () => {
  const b = newShell();
  const r = await b.exec("echo piped | host-node -e \"process.stdin.pipe(process.stdout)\"");
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, "piped\n");
});

test("arguments outside the allow-list are refused before spawn", async () => {
  const b = newShell();
  const flag = await b.exec("host-node -p 1+1");
  assert.equal(flag.exitCode, 2);
  assert.equal(flag.stdout, "");
  assert.equal(flag.stderr, "host-node: arguments not allowed: -p 1+1\n");
  // A positional script file is refused: -e must lead and be the only flag.
  const positional = await b.exec("host-node script.js");
  assert.equal(positional.exitCode, 2);
  assert.equal(positional.stdout, "");
  const extra = await b.exec("host-node -e \"console.log(1)\" extra.js");
  assert.equal(extra.exitCode, 2);
  assert.equal(extra.stdout, "");
  const bare = await b.exec("host-node");
  assert.equal(bare.exitCode, 2);
  assert.equal(bare.stdout, "");
});

test("a script file smuggled in before -e is never executed", async () => {
  // evil.js writes a marker when node executes it; the guard must refuse before spawn.
  const marker = join(hostRoot, "executed-marker");
  const evil = join(hostRoot, "work", "evil.js");
  rmSync(marker, { force: true });
  writeFileSync(evil, `require("fs").writeFileSync(${JSON.stringify(marker)}, "pwned");\n`);
  const b = newShell();
  // Relative script file first: node would run it and push "-e" into its argv.
  const rel = await b.exec("host-node evil.js -e");
  assert.equal(rel.exitCode, 2);
  assert.equal(rel.stdout, "");
  assert.equal(rel.stderr, "host-node: arguments not allowed: evil.js -e\n");
  // Absolute script file first, through the command directly.
  const command = hostNode(hostRoot);
  const abs = await command.execute([evil, "-e"], {
    cwd: "/work",
    signal: new AbortController().signal,
    limits: { maxOutputSize: 1 << 20 },
    stdin: "",
  });
  assert.equal(abs.exitCode, 2);
  assert.equal(abs.stdout, "");
  assert.equal(abs.stderr, `host-node: arguments not allowed: ${evil} -e\n`);
  assert.equal(existsSync(marker), false, "the smuggled script file was executed");
});

test("flag-shaped bypass attempts are refused before spawn", async () => {
  const b = newShell();
  // "-e" as the script: node would parse it as another flag, not as code.
  const double = await b.exec("host-node -e -e");
  assert.equal(double.exitCode, 2);
  assert.equal(double.stdout, "");
  assert.equal(double.stderr, "host-node: arguments not allowed: -e -e\n");
  // "--input-type=module" before "-e": only the exact 2-argument shape is allowed.
  const inputType = await b.exec("host-node --input-type=module -e");
  assert.equal(inputType.exitCode, 2);
  assert.equal(inputType.stdout, "");
  assert.equal(
    inputType.stderr,
    "host-node: arguments not allowed: --input-type=module -e\n",
  );
  // The exact allowed shape still runs.
  const ok = await b.exec("host-node -e \"console.log('ok')\"");
  assert.equal(ok.exitCode, 0);
  assert.equal(ok.stdout, "ok\n");
});

test("a cwd that escapes the host root is refused before spawn", async () => {
  // The kernel hands the wrapper an already-normalized absolute virtual cwd, so the containment
  // check is defense in depth: exercise resolveChildCwd directly on hostile inputs.
  assert.equal(resolveChildCwd(hostRoot, "/work"), join(hostRoot, "work"));
  assert.equal(resolveChildCwd(hostRoot, "/"), resolve(hostRoot));
  assert.equal(resolveChildCwd(hostRoot, "/../etc"), null);
  assert.equal(resolveChildCwd(hostRoot, "relative"), null);
  assert.equal(resolveChildCwd(hostRoot, ""), null);
  assert.equal(resolveChildCwd(hostRoot, "/work/../../etc"), null);
  assert.equal(resolveChildCwd(hostRoot, "/work/.."), null);
  // A sibling prefix must not pass: root + sep, not a bare startsWith(root).
  // resolve(hostRoot + "/.." + basename) would sit next to the root; the sep check stops it.
  const root = resolve(hostRoot);
  const siblingCwd = "/.." + root.slice(root.lastIndexOf(sep)) + "-other";
  assert.equal(resolveChildCwd(hostRoot, siblingCwd), null);
  assert.ok(join(hostRoot, "work").startsWith(root + sep));
  // The wrapper refuses a hostile ctx.cwd before spawn (mock ctx, no shell involved).
  const command = hostNode(hostRoot);
  const hostile = await command.execute(["-e", "console.log(1)"], {
    cwd: "/../etc",
    signal: new AbortController().signal,
    limits: { maxOutputSize: 1 << 20 },
    stdin: "",
  });
  assert.equal(hostile.exitCode, 2);
  assert.match(hostile.stderr, /cwd escapes/);
  // A cwd inside the root still works through the shell.
  const b = newShell();
  const ok = await b.exec("host-node -e \"console.log(process.cwd())\"");
  assert.equal(ok.exitCode, 0);
  assert.equal(ok.stdout, join(hostRoot, "work") + "\n");
});

test("a program that was never exposed is not found", async () => {
  const b = newShell();
  const r = await b.exec("npm --version");
  assert.equal(r.exitCode, 127);
  assert.equal(r.stdout, "");
  assert.equal(r.stderr, "bash: npm: command not found\n");
});

test("the shared output byte cap counts UTF-8 bytes across stdout and stderr", async () => {
  const b = newShell({ executionLimits: { maxOutputSize: 512 } });
  // 200 three-byte characters: 200 code units but 600 UTF-8 bytes, over the 512-byte cap.
  const wide = await b.exec("host-node -e \"console.log('\\u4e2d'.repeat(200))\"");
  assert.equal(wide.exitCode, 126);
  assert.match(wide.stderr, /output limit exceeded/);
  // stdout and stderr share one counter: 300 + 300 ASCII bytes exceed the cap together.
  const both = await b.exec(
    "host-node -e \"process.stdout.write('x'.repeat(300)); process.stderr.write('y'.repeat(300))\"",
  );
  assert.equal(both.exitCode, 126);
  assert.match(both.stderr, /output limit exceeded/);
  // Under the cap, the full output comes through.
  const small = await b.exec("host-node -e \"console.log('x'.repeat(100))\"");
  assert.equal(small.exitCode, 0);
  assert.equal(small.stdout, "x".repeat(100) + "\n");
});

test("aborting the execution kills the host child with SIGKILL", async () => {
  const pidFile = join(hostRoot, "child.pid");
  rmSync(pidFile, { force: true });
  const b = newShell();
  const ac = new AbortController();
  // Single quotes inside the JS: the kernel's double-quoted word keeps them intact.
  const js =
    "require('fs').writeFileSync('" + pidFile + "', String(process.pid));" +
    " setTimeout(() => console.log('late'), 30000)";
  const pending = b.exec("host-node -e " + JSON.stringify(js), { signal: ac.signal });
  // Wait until the child has written its pid, then abort.
  let pid = 0;
  for (let i = 0; i < 100 && !pid; i++) {
    try {
      pid = Number(readFileSync(pidFile, "utf8"));
    } catch {
      await new Promise((r) => setTimeout(r, 50));
    }
  }
  assert.ok(pid > 0, "child pid file was not written");
  ac.abort();
  const r = await pending;
  assert.equal(r.exitCode, 124);
  assert.equal(r.stdout, "");
  // The child is really gone: SIGKILL, not a SIGTERM it could ignore. The exec promise can
  // resolve a few ms before the kernel reaps the child, so poll briefly for ESRCH.
  let gone = false;
  for (let i = 0; i < 200 && !gone; i++) {
    try {
      process.kill(pid, 0);
      await new Promise((r) => setTimeout(r, 25));
    } catch (e) {
      assert.equal(e.code, "ESRCH");
      gone = true;
    }
  }
  assert.ok(gone, `child ${pid} is still alive after the abort`);
});

test("the guide and this test carry the same wrapper source", () => {
  const doc = readFileSync(join(repoRoot, "docs", "host-programs.md"), "utf8");
  assert.ok(doc.includes(hostNode.toString()), "docs/host-programs.md drifted from the test");
  assert.ok(doc.includes(resolveChildCwd.toString()), "docs/host-programs.md drifted from the test");
  assert.ok(!doc.includes("ALLOWED_FLAGS"), "the unreachable flag set must stay removed");
});
