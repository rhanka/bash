# @sentropic/bash

A bash sandbox for Node and browsers, compiled to WebAssembly. It has zero runtime dependencies and denies
host access by default: a script sees no host file, network or process until you grant it.

It is a clean-room reimplementation that aims at functional parity with
[`just-bash` 3.6.0](https://github.com/vercel-labs/just-bash). Intended differences are listed in
[DIVERGENCES.md](DIVERGENCES.md).

> **Status: pre-release (`0.1.0-rc.0` under `next`) — security tests are not completed yet.** You get 82 Unix-like
> commands running in an isolated WebAssembly sandbox with zero runtime dependencies; `html-to-markdown`, `sqlite3`,
> `xan`, `python3` and `js-exec` are absent, `curl` is off unless opted in, browser lazy splitting is in progress,
> and every measured ratio cap vs `just-bash` 3.6.0 now passes (some absolute speed targets and `M5` remain open).
> The API and the WIT contract (`0.1.0-draft`) can still change. See [Status and known gaps](#status-and-known-gaps).

## Requirements

- Node `>= 22.12`, or a browser with WebAssembly.
- The package is ESM. On these Node versions, CommonJS code can also `require()` it.

## Install

Until the first release, build and pack a checkout. The build needs the Rust version pinned in
`rust-toolchain.toml` and the tools pinned in `tools/pins.json`:

```sh
node tools/fetch-tools.mjs   # downloads the pinned build tools
node tools/build.mjs
npm pack
```

Then install the tarball in your project. It has no dependencies and no install script, so this works offline:

```sh
npm install --offline /path/to/sentropic-bash-0.1.0-rc.0.tgz
```

## Quick start

### Node

```js
import { Bash } from "@sentropic/bash";

const bash = new Bash({ files: { "/data/fruits.txt": "pear\napple\nfig\n" } });
const { stdout, stderr, exitCode } = await bash.exec("sort /data/fruits.txt | head -n 2");
console.log(stdout); // "apple\nfig\n"
```

Files persist between `exec` calls on the same `Bash`. Variables, functions and the current directory do not: each
call starts again from the `env` and `cwd` of the constructor, or from those passed to `exec`. `execSync` is also available when no asynchronous capability is configured.

### Filesystems

By default files live in memory. Pass `fs` to choose another store:

| Class | Reads | Writes | Entry |
|---|---|---|---|
| `InMemoryFs` | memory | memory | Node, browser |
| `OverlayFs` | a host directory | memory; the host is never modified | Node |
| `ReadWriteFs` | a host directory | **the host directory** | Node |
| `MountableFs` | routes each path to the filesystem mounted there | same | Node, browser |

```js
import { Bash, InMemoryFs, OverlayFs, ReadWriteFs } from "@sentropic/bash";

// In memory, prepared by the host.
const memory = new Bash({ fs: new InMemoryFs({ "/hello.txt": "hi\n" }) });
await memory.exec("cat /hello.txt");

// Reads the host directory, keeps every write in memory.
const overlay = new OverlayFs({ root: "/srv/project" });
const preview = new Bash({ fs: overlay, cwd: overlay.getMountPoint() }); // "/home/user/project"
await preview.exec("ls && echo draft > notes.txt");

// Writes go to the host directory, which the script sees as "/".
const live = new Bash({ fs: new ReadWriteFs({ root: "/srv/output" }), cwd: "/" });
await live.exec("echo done > status.txt");
```

`OverlayFs` and `ReadWriteFs` refuse symbolic links unless you set `allowSymlinks: true`.

### Browser

```js
import { Bash } from "@sentropic/bash/browser";

await Bash.precompile(); // optional: fetches and compiles the kernel ahead of the first call
const bash = new Bash();
console.log((await bash.exec("seq 3 | paste -sd+ -")).stdout); // "1+2+3\n"
```

The browser entry has no `node:` import. It fetches `kernel.core.wasm` from its own URL; pass a URL, a `Response`,
bytes or a `WebAssembly.Module` to `precompile()` to load it from elsewhere. CI runs this entry under Node; its
behaviour in a real browser is `unverified`.

### Agent

`@sentropic/bash/agent` provides a sealed shell for model-written scripts. Inputs are under `/input`, writes are
accepted only under `/scratch`, and a small command set is available. `analyze` lists the commands of a script
without running it.

```js
import { analyze, forAgent } from "@sentropic/bash/agent";

const agent = forAgent({
  files: { "/input/log.txt": "ok\nerror: disk full\n" },
  read: async ({ key }) => null, // the host answers the script's `read` requests
});

const script = "grep -n error /input/log.txt";
const { sites } = await analyze(agent, script);
console.log(sites.map((site) => site.name)); // ["grep"]

const result = await agent.exec(script, { timeoutMs: 2000 });
console.log(result.stdout);         // "2:error: disk full\n"
console.log(result.metrics.status); // "completed"
```

Bundlers that apply the `browser` condition get the browser variant. It is also exported as
`@sentropic/bash/agent/browser`.

## Host programs

The sandbox never starts a host program. `git`, `make`, `node` and the like answer `command not found` until you
expose them as custom commands:

```js
import { execFile } from "node:child_process";
import { Bash, defineCommand } from "@sentropic/bash";

const gitVersion = defineCommand("git", (args, ctx) => new Promise((resolve) => {
  if (args.length !== 1 || args[0] !== "--version") {
    resolve({ stdout: "", stderr: "git: arguments not allowed\n", exitCode: 2 });
    return;
  }
  const options = { signal: ctx.signal, killSignal: "SIGKILL", env: { PATH: process.env.PATH ?? "" } };
  execFile("git", args, options, (error, stdout, stderr) => {
    resolve({ stdout, stderr, exitCode: error ? 1 : 0 });
  });
}), { trusted: false });

const bash = new Bash({ customCommands: [gitVersion] });
await bash.exec("git --version");
```

A custom command runs in your process, **outside the sandbox**. `trusted: false` makes `ctx.env` read-only and
removes `ctx.assignShellVariable`; it does not isolate the program you start. Read
[Exposing host programs as commands](docs/host-programs.md) before you expose anything: it covers argument
allow-lists, directory mapping, output caps and aborts.

Network access is separate: `curl` is registered only when you pass `network` or `fetch`.

## Limits

Every shell runs under a limit profile. The default is `contain`.

| Profile | Execution time | Output | Filesystem | Kernel memory ceiling |
|---|---:|---:|---:|---:|
| `micro` | 10 s | 8 MiB | 32 MiB | 64 MiB |
| `contain` | 60 s | 32 MiB | 128 MiB | 256 MiB |
| `hardened` | 30 s | 10 MiB | 128 MiB | 256 MiB |
| `normal` | 1 h | 256 MiB | 1 GiB | 1,856 MiB |

`executionLimits` overrides single values. `timeoutMs` and `signal` bound one call:

```js
const bash = new Bash({
  executionLimitProfile: "micro",
  executionLimits: { maxLoopIterations: 1000 },
});

const looped = await bash.exec("while true; do :; done");
console.log(looped.exitCode); // 126: a limit was reached

const controller = new AbortController();
const bounded = await new Bash().exec("while true; do :; done", { timeoutMs: 100, signal: controller.signal });
console.log(bounded.exitCode); // 124: timed out or aborted
```

`sleep` advances a virtual clock and returns at once, unless you pass a `sleep` function.

A long-lived shell can give memory back with `compact()`. With `journal: true`, `compact()` can also rebuild the
shell after a kernel trap; without it, a trapped shell rejects with `KernelPoisonedError`. The journal keeps a copy
of the volume on the host, so it can use up to twice the volume's size.

```js
const durable = new Bash({ journal: true });
await durable.exec("echo state > /tmp/state");
await durable.compact();
```

## Packages

| Package | Packed size | Contents |
|---|---:|---|
| `@sentropic/bash` | ~1.05 MB | Default binding. No WebAssembly component |
| `@sentropic/bash-jco` | ~2.06 MB | Same kernel through a `jco` binding, plus the component `dist/kernel.component.wasm` |

Sizes were measured on `502f06f989`. `@sentropic/bash` is prepared at `0.1.0-rc.0` (`publishConfig.access: "public"`,
`publishConfig.tag: "next"`, pre-release). `@sentropic/bash-jco` remains `private` at `0.0.0`.

## Status and known gaps

Parity with `just-bash` 3.6.0, measured on `502f06f989` (after #406):

| Measure | Result |
|---|---:|
| Registered commands | 82 of 85 |
| Parity suite, passed | 2,408 of 2,674 (90.05%); 0 failed, 266 excluded |
| Multi-step cases, exact match | 1,568 of 1,786 (87.79%) |
| Script steps, exact match | 9,204 of 9,679 (95.09%) |
| Distinct scripts, exact match | 8,237 of 8,700 (94.68%) |

On `cbdd5300eb` (after #430, #432, #433 and #436), CI ran 2,683 parity tests: 2,421 passed, 0 failed, 262 excluded. Defects
DEF-D1 (#425), DEF-D2 (#426), DEF-D3 (#436), DEF-D4 (#432) and DEF-D5 (#433) were fixed after the `502f06f989` replay. The exact-match
rates have not been measured again since.

Known gaps:

- Security tests are not completed yet; treat `0.1.0-rc.0` strictly as a pre-release (`next` dist-tag).
- `html-to-markdown`, `sqlite3` and `xan` are absent. `python3` and `js-exec` do not run either.
- `yq now` returns `0`, matching the sandbox clock divergence in `V129`.
- Browser entrypoints (`@sentropic/bash/browser`, `@sentropic/bash/agent/browser`) have zero `node:` imports and pass
  `test/l1d-browser.test.mjs`, but an end-to-end headless Chromium + Vite pilot and lazy splitting are still in progress.
- All ratio caps against `just-bash` 3.6.0 pass (`M4_sed`, `M4_grep`, `M3bW`, `M4_awk`, `M4_sort`, `M5`), though some
  absolute speed targets remain open.

[docs/FEATURE_MATRIX.md](docs/FEATURE_MATRIX.md) has the full command list and the details of each gap.
[CHANGELOG.md](CHANGELOG.md) lists the changes.

## License

[Apache-2.0](LICENSE) — see [NOTICE](NOTICE) for copyright and third-party notices.
