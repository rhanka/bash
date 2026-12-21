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
- `virtualSystem?: { nproc?, memTotalBytes?, uptimeSec?, user?, group?, hostname? }` — deterministic overrides for virtual system inspection commands (zero host access).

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

## Commands in PR 2 (virtual system inspection)

All commands are deterministic and describe the sandbox only (never the host):
process identity comes from `/proc/self/status`, limits from `ctx.limits`, and
disk usage from `ctx.fs`.

- `pgrep` / `pkill` — `-f`, `-l` (`pgrep`), `-x`, `-u USER`; exit `0` matched, `1` no match, `2` syntax/regex error. `pkill` is a virtual no-op and never kills the sandbox.
- `ps` — `-e`, `-f`, `-o pid,comm,args` (and `ppid`, `user`, `uid`, `gid`, `stat`, `time`), `aux`.
- `df` — `-h`, `-k`, `-P`, `[FILE...]`.
- `free` — `-h`, `-m`, `-b`, `-k`.
- `uptime` — default summary and `-p` pretty format.
- `id` — `-u`, `-g`, `-n`, `[USER]`.
- `nproc` — `--all`, `--ignore=N`.

## Commands in PR 5 (data and binary utilities)

- `dd` — `if=`, `of=`, `bs=`, `ibs=`, `obs=`, `count=`, `skip=`, `seek=`, `conv=notrunc,ucase,lcase,sync,noerror`, `status=none|noxfer|progress`.
- `xxd` — `-c`, `-g`, `-h`, `-i`, `-l`, `-n`, `-o`, `-p`/`-ps`, `-r`, `-s`, `-u`, `-v`.
- `shuf` — `-e`, `-i`, `-n`, `-o`, `-r`, `-z`, `--help`, `--version`.

Intentional divergences from GNU coreutils / vim `xxd`:

1. `shuf` uses a fixed-seed xorshift64* PRNG so output is deterministic across
   runs and platforms (no `Math.random`, no host entropy). `--random-source` is
   rejected with an error.
2. `shuf -r` (`--repeat`) without `-n` caps output at the input line count
   instead of looping forever.
3. `dd` prints a deterministic `0 s` elapsed time in its transfer summary so
   repeated runs produce identical stderr.
4. `dd` with `seek=` on stdout pads NUL bytes instead of failing with
   `Illegal seek`, because sandbox stdout is buffered.
5. `xxd` with a negative `-s` seek on stdin reads buffered stdin from the end
   instead of exiting `4` (`Sorry, cannot seek.`).

## Commands in PR 6 (text utilities: sha512sum and bc)

- `sha512sum` — `-b`, `-c`, `--tag`, `-t`, `-z`, `--ignore-missing`, `--quiet`,
  `--status`, `--strict`, `-w`, `--help`, `--version`; pure JS FIPS 180-4
  SHA-512 core, GNU coreutils digest and check formats.
- `bc` — `-l`, `-q`, `-s`, `-w`, `--help`, `--version`; arbitrary-precision
  scaled-decimal evaluator with GNU bc(1) precedence, ibase/obase, `scale`,
  `last`, `print`, comments, functions, arrays, and line-level error recovery.
  Output lines wrap at 70 columns with a trailing backslash, as in GNU bc.

Intentional divergences from GNU bc 1.07.1:

1. `bc` reports its version as `bc 0.0.0` and never prints a startup banner,
   so scripted runs are deterministic (`-q` is accepted and is a no-op).
2. A non-zero scale in an exponent (`-2^0.5`) truncates the fractional part
   toward zero and emits a `Runtime warning` on stderr instead of failing,
   matching GNU bc's warning path.

## Commands in PR 9 (archive utility: unzip)

- `unzip` — `-l`, `-t`, `-p`, `-z`, `-q`, `-o`, `-n`, `-j`, `-d DIR`, `-x PAT...`,
  `[PAT...]`, `--help`, `--version`; central directory parsing, store and
  deflate (`DecompressionStream("deflate-raw")` with pure-JS RFC 1951 fallback),
  CRC-32 verification, Zip Slip and symlink-escape guards, zip-bomb caps
  (`maxArchiveEntries`, `maxArchiveBytes`, `maxArchiveEntryBytes`,
  `maxArchiveCompressedBytes`, 100:1 ratio cap above 16 KiB), and clean refusal
  of encrypted, multi-disk, and ZIP64 archives.

Intentional divergences from Info-ZIP UnZip 6.00:

1. `-p` binary output (bytes `>= 0x80`) is API-edge-only: direct `bash.exec()`
   returns exact bytes via `stdoutKind: "bytes"`, whereas sandbox pipes and
   file redirects pass custom-command output through `encode_surrogates` and
   UTF-8-expand bytes `>= 0x80` (a pre-existing kernel/host channel limitation
   affecting `unzip -p`, `dd`, and `xxd`; custom commands receive no fd/tty
   metadata to detect pipes/redirects at runtime). Use `-d` for binary VFS
   extraction until the raw custom-command stdout channel lands.
2. Zip Slip paths (`../`, absolute, backslash, drive prefix, NUL) are
   hard-refused with exit `2` instead of sanitized; archive symlink entries and
   symlink pivots are refused with exit `2` in extract, `-t`, and `-p` (listed
   in `-l` with exit `0`).
3. Encrypted archives are refused up front with exit `81` across all modes
   including `-l` (host lists exit `0` and skips/exits `5` on extract/`-p`).
4. Multi-disk and ZIP64 archives uniformly exit `3`; unsupported compression
   methods (including bzip2 method `12`) exit `81` (host exits `6` for bzip2).
5. Zip-bomb caps (entry count, total bytes, per-entry bytes, compressed archive
   bytes, and 100:1 ratio above 16 KiB) exit `50`; host has no caps.
6. Non-interactive conflict handling: when a target exists without `-o` or `-n`,
   `unzip` never reads stdin, skips the file, prints a single-line hint, and
   exits `1`.
7. Corrupt CRC reports both computed and expected hex CRCs, aborts at the first
   bad entry with exit `2`, and emits no corrupt bytes under `-p`.
8. `--help`, `--version` (`0.0.0`), and usage errors on invalid option / no args
   emit compact companion text with matching exit codes (`0` / `10`).

## Commands in PR 10a (zstd decoder core and CLI)

- `zstd`, `unzstd`, `zstdcat` — `-d`/`--decompress`, `-c`/`--stdout`, `-o FILE`,
  `-f`/`--force`, `-k`/`--keep`, `--rm`, `-q`/`--quiet`, `-t`/`--test`,
  `-h`/`-H`/`--help`, `-V`/`--version`. Pure JS RFC 8878 entropy/bitstream core
  (reverse bit reader, FSE, Huffman 1/4-stream, XXH64), frame headers, skippable
  and multi-frame streams, raw and RLE blocks, checksum check, output byte cap,
  and 128 MiB window-size cap (matching host zstd). Compression without `-d`/`-t` exits `1` before side effects.
- Remaining for PR 10b: compressed blocks (literals, sequence FSE decoding,
  repeat offsets, match copy across window history) and compressed host vectors.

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
