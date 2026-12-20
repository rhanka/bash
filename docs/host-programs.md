# Exposing host programs as commands

The sandbox never launches host programs on its own. `node`, `npm`, `gh`, `docker`, `cargo`,
`python3` and every other real executable are **not** reachable from a script unless the embedder
explicitly exposes them, one by one, as custom commands. This guide shows how to do that safely.

## Security model

- **Default deny.** A `new Bash()` with no options runs only the built-in commands. There is no
  host filesystem, no network and no process access. An unexposed program name fails with
  `bash: <name>: command not found` and exit code 127.
- **The embedder owns the code and the risk.** A custom command runs in the host process, with the
  host's privileges, outside the WASM sandbox. Everything it can do, your whole application can do.
  Exposing `docker` or `cargo` means any script processed by that shell can invoke them with the
  arguments you allow.
- **Expose the minimum.** Prefer a narrow wrapper (one subcommand, an argument allow-list, a
  read-only directory) over handing out a general-purpose tool.
- **Limits still apply.** The kernel enforces `executionLimits` on the script side (output size,
  execution time, command count). Your wrapper must enforce them on the host side too: the child
  process is yours to bound.

A custom command is declared with `defineCommand(name, execute, options?)` (or as a plain
`{ name, execute }` object) and passed in `customCommands`, or added later with
`bash.registerCommand()`. `execute(args, ctx)` receives the already-expanded argument array and a
context, and resolves to `{ stdout, stderr, exitCode }`:

- `ctx.cwd` — the shell's current directory, in the **virtual** filesystem.
- `ctx.fs` — the virtual filesystem (`IFileSystem`); `ctx.fs.resolvePath(ctx.cwd, p)` maps a
  script-supplied path into it.
- `ctx.stdin` — the standard input of the command (string).
- `ctx.env` — the shell environment (`Map`).
- `ctx.signal` — an `AbortSignal` that fires when the execution is aborted or times out.
- `ctx.limits` — the resolved `ExecutionLimits` (`maxOutputSize`, `maxExecutionTimeMs`,
  `maxStringLength`, ...).

## Example: wrapping one host program

The example below exposes `node -e <script>` under the name `host-node`. It is deliberately
small: an argument allow-list, a cwd mapping from the virtual FS to a host directory the embedder
chose, stdin/stdout/stderr piping, exit-code propagation, abort handling and output caps taken
from `ctx.limits`. It uses only `node:child_process` — no third-party dependency.

```js
import { spawn } from "node:child_process";
import { Bash, defineCommand } from "@sentropic/bash";

// The only host directory the child may see. The embedder picks it; the virtual cwd is appended to it.
const HOST_ROOT = "/srv/sandbox-work";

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

const bash = new Bash({
  cwd: "/work",
  customCommands: [hostNode(HOST_ROOT)],
});

const r = await bash.exec('host-node -e "console.log(1 + 1)"');
console.log(r.stdout);   // "2\n"
console.log(r.exitCode); // 0
```

Notes on the mapping: the child's `cwd` is a **host** directory (`HOST_ROOT` + the virtual cwd),
so a script that writes files through the host program writes into that host directory, not into
the virtual FS. If you want the child to read virtual files, copy them out first with
`ctx.fs.readFile()` and pass the content to the child (via stdin, an argument or a temp file you
create yourself). Never pass a virtual path straight to a host program: it would resolve on the
host filesystem.

## Exposing several tools with a small helper

The helper below lives **in your application**, not in the package. It builds one wrapper per
tool from a declarative table, so each exposure stays a one-line, auditable decision:

```js
import { spawn } from "node:child_process";
import { Bash, defineCommand } from "@sentropic/bash";

// name -> { bin, allowedFlags, hostCwd, maxOutputBytes }
const TOOLS = {
  "host-node": { bin: process.execPath, allowedFlags: ["-e"], hostCwd: "/srv/sandbox-work", maxOutputBytes: 1 << 20 },
  "host-gh":   { bin: "/usr/bin/gh",     allowedFlags: ["auth", "status"], hostCwd: "/srv/sandbox-work", maxOutputBytes: 1 << 16 },
};

function exposeTools(table) {
  return Object.entries(table).map(([name, t]) =>
    defineCommand(name, async (args, ctx) => {
      for (const a of args) {
        if (a.startsWith("-") && !t.allowedFlags.includes(a)) {
          return { stdout: "", stderr: `${name}: argument not allowed: ${a}\n`, exitCode: 2 };
        }
      }
      const cap = Math.min(t.maxOutputBytes, ctx.limits.maxOutputSize);
      return await new Promise((resolve) => {
        const child = spawn(t.bin, args, {
          cwd: t.hostCwd,
          env: { PATH: process.env.PATH ?? "" },
          stdio: ["pipe", "pipe", "pipe"],
          signal: ctx.signal,
        });
        let stdout = "", stderr = "", truncated = false;
        child.stdout.setEncoding("utf8");
        child.stderr.setEncoding("utf8");
        child.stdout.on("data", (d) => {
          if (stdout.length + d.length > cap) { truncated = true; child.kill("SIGKILL"); }
          else stdout += d;
        });
        child.stderr.on("data", (d) => {
          if (stderr.length + d.length > cap) { truncated = true; child.kill("SIGKILL"); }
          else stderr += d;
        });
        child.stdin.on("error", () => {});
        child.on("error", (e) => {
          resolve({ stdout, stderr: stderr + `${name}: ${e.message}\n`, exitCode: 127 });
        });
        child.on("close", (code) => {
          if (truncated) stderr += `${name}: output limit exceeded\n`;
          resolve({ stdout, stderr, exitCode: truncated ? 126 : code ?? 1 });
        });
        child.stdin.end(ctx.stdin);
      });
    }),
  );
}

const bash = new Bash({ customCommands: exposeTools(TOOLS) });
```

Add or remove a tool by editing the `TOOLS` table; each entry states its binary, its allowed
flags, the host directory it may touch and its output cap.

## What not to do

- **No shell string interpolation.** Never build a command line by concatenating script-supplied
  strings and hand it to `spawn(bin, { shell: true })`, `exec()` or `execSync()`. Always pass an
  argument **array** to `spawn`/`execFile`: the kernel has already done the shell parsing, and a
  second shell would re-interpret metacharacters (`;`, `` ` ``, `$()`, `>`).
- **No `"*"` wildcard.** Do not "allow all flags" or "allow any argument" to keep the example
  short. An allow-list that accepts everything is no allow-list: `node` with arbitrary arguments
  is arbitrary code execution, `gh` with arbitrary arguments can touch your repositories.
- **No host path from the script.** Do not pass `ctx.cwd` or a script argument directly as a host
  path. Map virtual paths through a fixed host root you control, and reject anything that
  escapes it (`..`, absolute host paths).
- **No inherited environment or stdio.** Do not spawn with the default `env`/`stdio`: the child
  would see your secrets and your terminal. Pass a minimal `env` and explicit pipes.
- **No unbounded output.** A child that prints without limit can exhaust the host memory before
  the kernel's `maxOutputSize` applies. Cap stdout and stderr yourself, from `ctx.limits`.
- **No ignoring `ctx.signal`.** Without it, an aborted or timed-out execution leaves the host
  process running.

## Test

`test/docs-host.test.mjs` runs the single-tool example above against a harmless host program
(`node -e`) and checks the output, the exit code, stdin piping, the argument allow-list, the
output cap, abort handling and the not-found case. A drift test fails if the wrapper source in
this guide and in the test ever diverge.
