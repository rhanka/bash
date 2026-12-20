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


(continued in the next commit)
