# @sentropic/bash-companion

Optional, zero-dependency, pure-ESM companion commands for `@sentropic/bash`.
The package name is provisional and marked `private: true` until confirmed.

Keeping these commands outside `@sentropic/bash` keeps the core WASM binary
strictly at `just-bash` parity and byte-identical.

## Usage

```js
import { Bash } from "@sentropic/bash";
import { companionCommands } from "@sentropic/bash-companion";

const bash = new Bash({
  customCommands: companionCommands(),
});
const result = await bash.exec("nice -n 10 echo hi");
```

You can also import only the pass-through prefixes from
`@sentropic/bash-companion/prefixes` or register commands individually with
`bash.registerCommand(cmd)`.

Options on `companionCommands(opts)` and `prefixCommands(opts)`:

- `include?: string[]` — keep only the listed command names.
- `exclude?: string[]` — omit the listed command names.
- `eager?: boolean` — default `false` (returns `LazyCommand` descriptors).

## Security model

- Every exported descriptor sets `trusted: false`, so `ctx.env` is frozen,
  `ctx.assignShellVariable` is omitted, and `ctx.fs` runs behind the revocable
  scope membrane.
- Zero third-party dependencies and zero `node:*` imports in `src/` (works in
  Node 22+ and browsers).

## Commands in PR 1

- `nice` — validates `-n`/`--adjustment`; prints `0` with no operand; exits `125` on option/number error.
- `nohup` — validates options; exits `125` on missing operand or bad option; never attached to a tty in the sandbox VFS so no `nohup.out` is created and streams pass through.
- `ionice` — validates `-c`/`--class`, `-n`/`--classdata`, `-t`, `-p`, `-P`, `-u`; queries `/proc/self/status` when no command is given.
- `setsid` — validates `-c`, `-f`, `-w`; exits `1` on missing operand or bad option.

## Known differences vs in-kernel wrappers

Because prefix wrappers re-enter the shell through `ctx.exec`:

1. Parent shell functions, aliases, unexported variables, and extra fds (`3..9`)
   are not visible to the wrapped command.
2. Child stdout and stderr are buffered and charged against `maxOutputSize` in
   both the child and parent fibers; `maxExecDepth` increases by 1 per wrapper.
3. Work units (`maxWorkUnits`) and command count (`maxCommandCount`) are shared;
   when a limit trips on the last command, the exit code is `126` with stderr
   reporting the limit, while `ExecResult.status` remains `"completed"`.
4. Registering any custom command disables `bash.execSync()` on that instance
   (`AsyncCapabilityError`).
