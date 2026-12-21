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
- `ctx.stdin` — the standard input of the command, as a **latin1 byte string** (one byte per code
  unit). Pass it to `child.stdin.end(ctx.stdin, "latin1")`; the default UTF-8 encoding would
  re-encode every byte above 0x7F.
- `ctx.env` — the shell environment (`Map`). With `defineCommand(name, execute, { trusted: false })`
  it is read-only and `ctx.assignShellVariable` is omitted; the default `trusted: true` lets the
  command mutate the shell's environment.
- `ctx.signal` — an `AbortSignal` that fires when the execution is aborted or times out.
- `ctx.limits` — the resolved `ExecutionLimits` (`maxOutputSize`, `maxExecutionTimeMs`,
  `maxStringLength`, ...).

Note that `BashOptions` also has opt-in sandboxed `javascript` (`node`/`js-exec`) and `python`
(`python3`/`python`) flags: those run inside the sandbox, which is a different thing from exposing
a real host executable as described here.

## Example: wrapping one host program

The example below exposes `node -e <script>` under the name `host-node`. It is deliberately
small: a positional argument policy, a cwd mapping from the virtual FS to a host directory the
embedder chose, stdin/stdout/stderr piping, exit-code propagation, abort handling with `SIGKILL`
and a shared UTF-8 output byte cap taken from `ctx.limits`. It uses only `node:child_process` —
no third-party dependency.

```js
import { spawn } from "node:child_process";
import { resolve, sep } from "node:path";
import { Bash, defineCommand } from "@sentropic/bash";

// The only host directory the child may see. The embedder picks it; the virtual cwd is mapped into it.
const HOST_ROOT = "/srv/sandbox-work";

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

const bash = new Bash({
  cwd: "/work",
  customCommands: [hostNode(HOST_ROOT)],
});

const r = await bash.exec('host-node -e "console.log(1 + 1)"');
console.log(r.stdout);   // "2\n"
console.log(r.exitCode); // 0
```

Notes on the mapping:

- The argument guard pins the shape to exactly `-e <script>`: `-e` must be `args[0]` and the
  script must not start with `-`. Checking only that `-e` appears *somewhere* would let
  `host-node <file> -e` through, and node would execute `<file>` as a script (everything
  after the script name lands in its `argv`, flags included). A script that starts with
  `-` is refused too: it would be parsed as another flag, not as code.
- The child's `cwd` is a **host** directory (the virtual cwd mapped under `HOST_ROOT`), so a
  script that writes files through the host program writes into that host directory, not into the
  virtual FS. If you want the child to read virtual files, copy them out first with
  `ctx.fs.readFile()` and pass the content to the child (via stdin, an argument or a temp file you
  create yourself). Never pass a virtual path straight to a host program: it would resolve on the
  host filesystem.
- `resolveChildCwd` rejects a relative `ctx.cwd` and any `..` segment, then maps the rest
  under the root and double-checks the result with `insideRoot`: the resolved target must be
  the root itself or under `root + path.sep`, so a sibling prefix like
  `/srv/sandbox-work-other` cannot pass even though it starts with the root string (the `..`
  rejection already stops `/../etc`; the `insideRoot` check is defense in depth behind it).
  **Symlink caveat:** `path.resolve` is purely lexical; a symlink inside `HOST_ROOT` pointing
  outside it would still be followed by the child. If the directory tree is not fully under
  your control, canonicalize both sides with `fs.realpathSync` (when the target exists) and
  compare the real paths the same way.
- The output cap is a single counter of **raw bytes** (`chunk.length` on the `Buffer` chunks,
  no `setEncoding`) shared by stdout and stderr, because that is what the kernel charges
  against `maxOutputSize`. Counting string lengths or capping each stream separately would let
  non-ASCII output through at up to 3x the cap, or 2x the cap across the two streams. The
  chunks are concatenated with `Buffer.concat` and decoded once at the end: decoding each
  chunk separately would turn a UTF-8 sequence split across two chunks into replacement
  characters. The truncation notice's bytes are reserved from the cap up front, so the
  returned stdout + stderr + notice never exceed `maxOutputSize` — otherwise the kernel would
  replace stderr with its own "total output size exceeded" message and the real error output
  would be lost. Once the cap is hit the child is killed and both streams are destroyed, so no
  further output is accumulated.
- `killSignal: "SIGKILL"` makes an abort un-ignorable: the default `SIGTERM` lets a child that
  handles or ignores it keep running after the execution was aborted. Check
  `ctx.signal?.aborted` before spawning too, so an already-aborted execution never spawns at all.

## Exposing several tools with a small helper

The helper below lives **in your application**, not in the package. It builds one wrapper per
tool from a declarative table, so each exposure stays a one-line, auditable decision. Every
argument is checked before spawn: `allowedFlags` against each argument that starts with `-`,
`allowedSubcommands` against the first positional argument, and `allowedArgs` — per
subcommand — against the exact tuple of remaining positional arguments.

```js
import { spawn } from "node:child_process";
import { Bash, defineCommand } from "@sentropic/bash";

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

const bash = new Bash({ customCommands: exposeTools(TOOLS) });
```

Add or remove a tool by editing the `TOOLS` table; each entry states its binary, its allowed
flags, its subcommands, the allowed argument tuples per subcommand, the host directory it may
touch and its output cap. With the table above, `host-gh auth status` and `host-gh status`
are allowed, while `host-gh auth login`, `host-gh auth token`, `host-gh repo delete ...`,
`host-gh api ...` and a bare `host-gh` are refused before spawn. A flag that takes a value
(like `--repo o/r`) would need its value parsed and checked too, which is why this table
allows no flags at all. For a tool whose arguments cannot be enumerated in the table (like
`host-node -e <script>`), write a dedicated wrapper that checks the exact argument shape
itself, as the `hostNode` example above does.

## What not to do

- **No shell string interpolation.** Never build a command line by concatenating script-supplied
  strings and hand it to `spawn(bin, { shell: true })`, `exec()` or `execSync()`. Always pass an
  argument **array** to `spawn`/`execFile`: the kernel has already done the shell parsing, and a
  second shell would re-interpret metacharacters (`;`, `` ` ``, `$()`, `>`).
- **No `"*"` wildcard.** Do not "allow all flags" or "allow any argument" to keep the example
  short. An allow-list that accepts everything is no allow-list: `node` with arbitrary arguments
  is arbitrary code execution, `gh` with arbitrary arguments can touch your repositories. Check
  flags, subcommands and positional arguments — an allow-list that only looks at arguments
  starting with `-` lets `host-gh repo delete ...` straight through.
- **No host path from the script.** Do not pass `ctx.cwd` or a script argument directly as a host
  path. Map virtual paths through a fixed host root you control, resolve both sides with
  `path.resolve`, and reject anything that is not the root itself or under `root + path.sep`
  (canonicalize with `fs.realpathSync` if symlinks are a concern).
- **No inherited environment or stdio.** Do not spawn with the default `env`/`stdio`: the child
  would see your secrets and your terminal. Pass a minimal `env` and explicit pipes.
- **No unbounded output.** A child that prints without limit can exhaust the host memory before
  the kernel's `maxOutputSize` applies. Cap stdout and stderr yourself, from `ctx.limits`, with
  one shared byte counter, and keep the total (including any notice you append) under the cap.
- **No ignoring `ctx.signal`.** Without it, an aborted or timed-out execution leaves the host
  process running. Pass the signal with `killSignal: "SIGKILL"` so the child cannot survive the
  abort by ignoring `SIGTERM`.

## Test

`test/docs-host.test.mjs` runs the single-tool example above against a harmless host program
(`node -e`) and checks the output, the exit code, stdin piping, the positional argument policy
(including the `<file> -e`, `-e -e` and `--input-type=module -e` bypass attempts, proving a
smuggled script file is never executed), cwd containment (including the `root + path.sep`
check directly), the shared output byte cap with the truncation notice kept inside the
`maxOutputSize` budget, abort handling (the child ignores `SIGTERM`, so the test proves
`SIGKILL` was required and the child process is gone) and the not-found case. It also runs
the `exposeTools` helper against the documented `host-gh` invocations, allowed and denied.
A drift test fails if the wrapper sources in this guide and in the test ever diverge.
