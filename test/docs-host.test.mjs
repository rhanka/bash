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
// True when target is the root itself or sits under root + sep; a sibling prefix whose
// name merely starts with the root string (like "/srv/sandbox-work-other") fails.
function insideRoot(root, target) {
  return target === root || target.startsWith(root + sep);
}

// Maps the virtual cwd into hostRoot, rejecting anything that escapes it.
function resolveChildCwd(hostRoot, cwd) {
  if (!cwd.startsWith("/") || cwd.split("/").includes("..")) return null;
  const root = resolve(hostRoot);
  const target = resolve(root, "." + cwd);
  return insideRoot(root, target) ? target : null;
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
      // Raw Buffer chunks per stream, concatenated once at the end: decoding each chunk
      // separately would corrupt a UTF-8 sequence split across two chunks.
      const chunks = { stdout: [], stderr: [] };
      let bytes = 0;
      let truncated = false;
      const notice = "host-node: output limit exceeded\n";
      // One shared byte counter for stdout + stderr (chunk.length on raw Buffers). The
      // notice bytes are reserved up front so stdout + stderr + notice never exceed the
      // cap: the kernel charges the returned strings against maxOutputSize and would
      // replace stderr with its own message if the total went over.
      const dataCap = Math.max(0, maxBytes - Buffer.byteLength(notice));
      const onData = (channel) => (chunk) => {
        if (truncated) return;
        bytes += chunk.length;
        if (bytes > dataCap) {
          truncated = true;
          child.kill("SIGKILL");
          child.stdout.destroy();
          child.stderr.destroy();
          return;
        }
        chunks[channel].push(chunk);
      };
      child.stdout.on("data", onData("stdout"));
      child.stderr.on("data", onData("stderr"));
      child.stdin.on("error", () => {});
      const finish = (code) => {
        const stdout = Buffer.concat(chunks.stdout).toString("utf8");
        let stderr = Buffer.concat(chunks.stderr).toString("utf8");
        if (truncated) stderr += notice;
        resolve({ stdout, stderr, exitCode: truncated ? 126 : code ?? 1 });
      };
      child.on("error", (err) => {
        resolve({ stdout: "", stderr: `host-node: ${err.message}\n`, exitCode: 127 });
      });
      child.on("close", (code) => finish(code));
      // ctx.stdin is a latin1 byte string: pass the encoding through, do not re-encode as UTF-8.
      child.stdin.end(ctx.stdin, "latin1");
    });
  });
}

// name -> { bin, allowedFlags, allowedSubcommands, allowedArgs, hostCwd, maxOutputBytes }
// allowedArgs maps a subcommand to the allowed argument tuples; the positionals after the
// subcommand must equal one tuple exactly, element for element.
const TOOLS = {
  "host-gh": {
    bin: "/usr/bin/gh",
    allowedFlags: [],
    allowedSubcommands: ["auth", "status"],
    allowedArgs: { auth: [["status"]], status: [[]] },
    hostCwd: "/srv/sandbox-work",
    maxOutputBytes: 1 << 16,
  },
};

function exposeTools(table) {
  return Object.entries(table).map(([name, t]) =>
    defineCommand(name, async (args, ctx) => {
      // Flags: every argument starting with "-" must be allow-listed. A flag that takes a
      // value would need its value parsed and checked here too; this table allows none.
      for (const a of args) {
        if (a.startsWith("-") && !t.allowedFlags.includes(a)) {
          return { stdout: "", stderr: `${name}: flag not allowed: ${a}\n`, exitCode: 2 };
        }
      }
      // Subcommand: the first positional argument must be allow-listed, and a tool that
      // lists subcommands requires one.
      const [sub, ...rest] = args.filter((a) => !a.startsWith("-"));
      if (sub === undefined) {
        if (t.allowedSubcommands.length > 0) {
          return { stdout: "", stderr: `${name}: subcommand required\n`, exitCode: 2 };
        }
      } else if (!t.allowedSubcommands.includes(sub)) {
        return { stdout: "", stderr: `${name}: subcommand not allowed: ${sub}\n`, exitCode: 2 };
      }
      // Arguments: per subcommand, the remaining positionals must equal one allowed tuple.
      const allowed = t.allowedArgs?.[sub];
      if (allowed && !allowed.some((tuple) => tuple.length === rest.length && tuple.every((a, i) => a === rest[i]))) {
        return { stdout: "", stderr: `${name}: arguments not allowed: ${rest.join(" ")}\n`, exitCode: 2 };
      }
      if (ctx.signal?.aborted) {
        return { stdout: "", stderr: `${name}: execution aborted\n`, exitCode: 124 };
      }
      const cap = Math.min(t.maxOutputBytes, ctx.limits.maxOutputSize);
      return await new Promise((resolve) => {
        const child = spawn(t.bin, args, {
          cwd: t.hostCwd,
          env: { PATH: process.env.PATH ?? "" },
          stdio: ["pipe", "pipe", "pipe"],
          signal: ctx.signal,
          killSignal: "SIGKILL",
        });
        // Raw Buffer chunks per stream, concatenated once at the end (see hostNode above).
        const chunks = { stdout: [], stderr: [] };
        let bytes = 0, truncated = false;
        const notice = `${name}: output limit exceeded\n`;
        // Shared byte counter; the notice bytes are reserved so the total stays under the cap.
        const dataCap = Math.max(0, cap - Buffer.byteLength(notice));
        const onData = (channel) => (chunk) => {
          if (truncated) return;
          bytes += chunk.length;
          if (bytes > dataCap) {
            truncated = true;
            child.kill("SIGKILL");
            child.stdout.destroy();
            child.stderr.destroy();
            return;
          }
          chunks[channel].push(chunk);
        };
        child.stdout.on("data", onData("stdout"));
        child.stderr.on("data", onData("stderr"));
        child.stdin.on("error", () => {});
        const finish = (code) => {
          const stdout = Buffer.concat(chunks.stdout).toString("utf8");
          let stderr = Buffer.concat(chunks.stderr).toString("utf8");
          if (truncated) stderr += notice;
          resolve({ stdout, stderr, exitCode: truncated ? 126 : code ?? 1 });
        };
        child.on("error", (e) => {
          resolve({ stdout: "", stderr: `${name}: ${e.message}\n`, exitCode: 127 });
        });
        child.on("close", (code) => finish(code));
        child.stdin.end(ctx.stdin, "latin1");
      });
    }),
  );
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

test("exposeTools allows and denies exactly the documented invocations", async () => {
  // Same policy table as the guide; only bin and hostCwd are swapped so the allowed
  // invocations spawn a harmless program (/bin/true ignores its arguments) in the scratch
  // directory instead of the real gh against /srv/sandbox-work.
  const testTools = {
    "host-gh": { ...TOOLS["host-gh"], bin: "/bin/true", hostCwd: hostRoot },
  };
  const b = new Bash({ cwd: "/work", customCommands: exposeTools(testTools) });
  // Allowed: the two invocations documented in the guide.
  const authStatus = await b.exec("host-gh auth status");
  assert.equal(authStatus.exitCode, 0);
  assert.equal(authStatus.stdout, "");
  assert.equal(authStatus.stderr, "");
  const status = await b.exec("host-gh status");
  assert.equal(status.exitCode, 0);
  // Denied subcommands.
  const repo = await b.exec("host-gh repo delete some/repo");
  assert.equal(repo.exitCode, 2);
  assert.equal(repo.stderr, "host-gh: subcommand not allowed: repo\n");
  const api = await b.exec("host-gh api user");
  assert.equal(api.exitCode, 2);
  assert.equal(api.stderr, "host-gh: subcommand not allowed: api\n");
  // Denied arguments per subcommand: the tuple must match exactly.
  const token = await b.exec("host-gh auth token");
  assert.equal(token.exitCode, 2);
  assert.equal(token.stderr, "host-gh: arguments not allowed: token\n");
  const login = await b.exec("host-gh auth login");
  assert.equal(login.exitCode, 2);
  assert.equal(login.stderr, "host-gh: arguments not allowed: login\n");
  const bareAuth = await b.exec("host-gh auth");
  assert.equal(bareAuth.exitCode, 2);
  assert.equal(bareAuth.stderr, "host-gh: arguments not allowed: \n");
  const extra = await b.exec("host-gh status now");
  assert.equal(extra.exitCode, 2);
  assert.equal(extra.stderr, "host-gh: arguments not allowed: now\n");
  // A bare call and a flag are refused too.
  const bare = await b.exec("host-gh");
  assert.equal(bare.exitCode, 2);
  assert.equal(bare.stderr, "host-gh: subcommand required\n");
  const flag = await b.exec("host-gh --repo some/repo status");
  assert.equal(flag.exitCode, 2);
  assert.equal(flag.stderr, "host-gh: flag not allowed: --repo\n");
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
  // The root + sep check itself, exercised directly: a sibling prefix shares the root
  // string but is not the root and not under root + sep.
  const root = resolve(hostRoot);
  assert.equal(insideRoot(root, root), true);
  assert.equal(insideRoot(root, join(root, "work")), true);
  assert.equal(insideRoot(root, root + "-other"), false);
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

test("the truncation notice stays inside the maxOutputSize budget", async () => {
  const b = newShell({ executionLimits: { maxOutputSize: 512 } });
  // 500 bytes on stdout then 100 on stderr: without reserving the notice bytes, 500 bytes
  // would be accumulated before the cap trips and the appended notice would push the
  // returned total to 533 — over 512 — so the kernel would replace stderr with its own
  // "total output size exceeded" message and the real error output would be lost.
  const r = await b.exec(
    "host-node -e \"process.stdout.write('x'.repeat(500)); process.stderr.write('y'.repeat(100))\"",
  );
  assert.equal(r.exitCode, 126);
  assert.match(r.stderr, /host-node: output limit exceeded/);
  assert.ok(!r.stderr.includes("total output size exceeded"), "the kernel replaced stderr");
  const total = Buffer.byteLength(r.stdout) + Buffer.byteLength(r.stderr);
  assert.ok(total <= 512, `returned ${total} bytes, over the 512-byte cap`);
});

test("aborting the execution kills the host child with SIGKILL", async () => {
  const pidFile = join(hostRoot, "child.pid");
  rmSync(pidFile, { force: true });
  const b = newShell();
  const ac = new AbortController();
  // Single quotes inside the JS: the kernel's double-quoted word keeps them intact.
  // The child ignores SIGTERM on purpose: only the SIGKILL of killSignal can stop it,
  // so the ESRCH poll below proves the abort did not rely on a SIGTERM it could ignore.
  const js =
    "require('fs').writeFileSync('" + pidFile + "', String(process.pid));" +
    " process.on('SIGTERM', () => {});" +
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
  assert.ok(doc.includes(insideRoot.toString()), "docs/host-programs.md drifted from the test");
  assert.ok(doc.includes(exposeTools.toString()), "docs/host-programs.md drifted from the test");
  assert.ok(!doc.includes("ALLOWED_FLAGS"), "the unreachable flag set must stay removed");
  // The policy table lines must match the guide byte for byte.
  for (const line of [
    'allowedFlags: [],',
    'allowedSubcommands: ["auth", "status"],',
    'allowedArgs: { auth: [["status"]], status: [[]] },',
  ]) {
    assert.ok(doc.includes(line), `docs/host-programs.md drifted from the test: ${line}`);
  }
});
