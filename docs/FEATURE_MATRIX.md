# Feature matrix

What `@sentropic/bash` implements, compared with `just-bash` 3.6.0, the reference.

- **State described:** `main` at `9c9d701101` (2026-12-27). Pre-release `0.1.0` prepared for `@sentropic/bash` (`next` dist-tag); nothing is published on npm yet.
- **Command source:** the `CommandSpec` records in `kernel/src/cmd/`, which the build turns into the registry.
- **Intended differences** are in [DIVERGENCES.md](../DIVERGENCES.md). This page lists coverage and open gaps.
- **MoonBash column:** `not covered` yet.

## Commands

`just-bash` 3.6.0 registers 85 commands by default. This package registers 82 of them and adds none.

| Category | Count | Commands |
|---|---:|---|
| Files and directories | 18 | `basename` `chmod` `cp` `dirname` `du` `file` `find` `ln` `ls` `mkdir` `mktemp` `mv` `readlink` `rm` `rmdir` `stat` `touch` `tree` |
| Text | 23 | `cat` `column` `comm` `cut` `diff` `expand` `fold` `head` `join` `nl` `od` `paste` `rev` `sort` `split` `strings` `tac` `tail` `tee` `tr` `unexpand` `uniq` `wc` |
| Search and stream editing | 6 | `awk` `egrep` `fgrep` `grep` `rg` `sed` |
| Structured data | 2 | `jq` `yq` |
| Archives and compression | 4 | `gunzip` `gzip` `tar` `zcat` |
| Checksums and encoding | 4 | `base64` `md5sum` `sha1sum` `sha256sum` |
| Shell and output | 13 | `alias` `bash` `clear` `echo` `false` `help` `history` `printf` `pwd` `sh` `time` `true` `unalias` |
| Environment and utilities | 12 | `date` `env` `expr` `hostname` `printenv` `seq` `sleep` `timeout` `which` `whoami` `xargs` `yes` |
| **Total** | **82** | |

Not counted above, in either package:

- `curl`, registered only when the embedder passes `network` or `fetch`.
- Shell builtins without a command entry, such as `cd`, `declare`, `read`, `set`, `test` and `trap`.

"Registered" does not mean that every option matches the reference.

### Absent

| Command | State |
|---|---|
| `html-to-markdown` | Not implemented (`V2` in DIVERGENCES.md) |
| `sqlite3` | Not implemented (`V2`) |
| `xan` | Not implemented (`V2`) |

The optional runtimes `python3`/`python` and `js-exec`/`node` are not available either (`V2`). Setting `python` or
`javascript` is accepted, and the commands return exit 127.

## Parity

Measured on `502f06f989`, after #406 and before #425 and #426:

| Measure | Exact | Total | Rate |
|---|---:|---:|---:|
| Parity suite, passed | 2,408 | 2,674 | 90.05% |
| Multi-step cases | 1,568 | 1,786 | 87.79% |
| Script steps | 9,204 | 9,679 | 95.09% |
| Distinct scripts | 8,237 | 8,700 | 94.68% |

The suite had 0 failures; the other 266 tests are recorded exclusions. All mismatches in the other three rows were
classified as recorded differences or test-harness limits.

On `9c9d701101` (after #430, #432, and #433), CI ran 2,683 parity tests: 2,421 passed, 0 failed, 262 excluded. The
other three measures have not been taken again since #425 and #426, so their current values are `unknown`.

## Defects fixed since that measurement

| Id | Fixed by | Defect |
|---|---|---|
| DEF-D1 | #425 | Expansions inside an unquoted `[...]` or extglob stayed literal: with `A=9`, `echo [$A]` printed `[$A]` |
| DEF-D2 | #426 | Associative array keys were not expanded: `m[$k]=v` stored the key `$k` |
| DEF-D4 | #432 | `null \| ldexp(error("zz"))` failed with exit 5 instead of returning `null` (also fixes `1\|ldexp(empty)\|isnan` -> `true`) |
| DEF-D5 | #433 | `printf 'x%a\|y\n' 1` cleared stdout instead of printing `x\|y` with the error (and advances full UTF-8 scalars) |

## Known gaps

### Minor defects

| Id | Command | Behaviour here | `just-bash` 3.6.0 |
|---|---|---|---|
| DEF-D3 | `yq` | `env.NAME` and `$ENV.NAME` give `null` for an exported variable; `now` gives `0` (matches `V129`) | The value; the current time |

### Associative array follow-ups from #426

Compared with GNU bash 5.3.9:

| Case | Behaviour here | GNU bash |
|---|---|---|
| `declare m[$k]=v` when the key has a space | Exit 1, nothing stored | Stores the key |
| `unset m[$k]` or `unset "m[$k]"` when the key is `@` or `*` | Removes **every** element | Removes only that key |
| `unset "m[$k]"` when the key has quotes, a backslash, `]` or `$(` | Tries the raw key first and removes the element | Keeps the element |

The single-quoted form, `unset 'm[$k]'`, matches GNU bash for all the keys tested.

The `l2-limits` test that runs under an 8,192 B live-memory budget now needs 8,184 B. That leaves 8 B of headroom,
so a small growth in kernel memory use will fail it.

## Pre-release status

| Item | State |
|---|---|
| npm | `@sentropic/bash` prepared at `0.1.0` (`publishConfig.access: "public"`, `publishConfig.tag: "next"`, not yet published). `@sentropic/bash-jco` remains `private` at `0.0.0` |
| WIT contract | `0.1.0-draft`, not frozen |
| Performance targets | 7 open breaches (below) |
| Browser bundle split | Deferred: the browser loads the whole kernel |
| Real browser run | `unverified`: CI runs the browser entry under Node |

### Performance

CI benchmark of `47cc40d256`. Each row marked "open" misses its absolute target, its ratio cap, or both. Every row is
faster, or uses less memory, than `just-bash` 3.6.0 in the same run.

| Metric | Here | `just-bash` | Target | Ratio | Ratio cap | State |
|---|---:|---:|---:|---:|---:|---|
| `M1` start-up | 23.9 ms | 123.6 ms | 25 ms | 0.194 | 0.21 | pass |
| `M3bF` 1,000-word `for` loop | 2.575 ms | 20.198 ms | 1.5 ms | 0.127 | 0.20 | open |
| `M3bW` arithmetic `while` loop | 8.335 ms | 24.803 ms | 1.5 ms | 0.336 | 0.20 | open |
| `M4_grep` | 3.242 ms | 17.630 ms | 2 ms | 0.184 | 0.18 | open |
| `M4_sed` | 17.019 ms | 68.905 ms | 8 ms | 0.247 | 0.11 | open |
| `M4_awk` | 11.032 ms | 97.625 ms | 8 ms | 0.113 | 0.13 | open |
| `M4_sort` | 21.960 ms | 1,413.950 ms | 4 ms | 0.016 | 0.43 | open |
| `M5` memory | 11.43 MB | 44.10 MB | 10 MB | 0.259 | 0.28 | open |

Six of the seven open rows are speed targets; `M5` is a memory target. Open breaches do not fail CI.
