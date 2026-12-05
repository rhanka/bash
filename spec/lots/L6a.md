# Lot L6a — State-coupled builtins

**Size.** 3 points, Strong (PLAN §8 L6a).
**Builder.** Sonnet 5.5; fallback Gemini 4 Argon.
**Review.** Carbon, full review of every slice PR, dispatched on a green `make check`.
**Branch.** `feat/l6a-builtins-state`, worktree `tmp/l6a-builtins-state` (landed as four PR slices `L6a-1` to `L6a-4`, each at most 1 500 changed lines with a 1 300-line target, every commit at most 150 changed lines).
**Outcome.** The twelve state-coupled builtins of PLAN §8 L6a (`declare`/`typeset`, `local`, `readonly`, `export`, `unset`, `eval`, `source`/`.`, `exec`, `command`, `builtin`, `read`, `mapfile`/`readarray`) expose their complete just-bash 3.6.0 option surface, listing formats, diagnostics and exit statuses inside the Rust/Wasm kernel, on top of the mechanisms L5 delivers (function frames and the `local` cell stack, the program stack of `eval`/`source`, the per-fiber fd table, persistent `exec` redirections, the dispatch order and the builtin id table). Every option row and every error row of §5 has an oracle case, the lot adds **0 B** of host JavaScript, and `M1` stays at or under 25.0 ms.

---

## 1. Lane rules

- **Clean-room Room 2.** Do not read, import, execute, or cite `just-bash`, `/home/antoinefa/src/bash/tmp/refs/just-bash`, or `/home/antoinefa/src/bash/tmp/bench-engines/just-bash`. Every behavioural rule, diagnostic string and limit needed is in this spec, `spec/lots/L5.md`, `spec/lots/L4.md`, `spec/SPEC_EVOL_BASH_SANDBOX.md`, `plan/PLAN_BASH_SANDBOX_V1.md`, and the committed snapshots under `test/cases/`. Behaviour marked `unverified` is "observed in reference, to confirm by snapshot": the Room-1 snapshot settles it; if a snapshot and this text disagree, the snapshot wins and the builder reports the difference to the conductor.
- **Oracle snapshots are Room 1 artifacts.** Room 1 records and commits every case of §6 (`test/cases/l6a/*.case.json` + `*.snap.json`) against `just-bash@3.6.0`, and any `DIVERGENCES.md` row and `test/parity/exclusions.json` entry the owner approves in §9, before the slice that consumes them branches. Room 2 never writes, regenerates or edits a `.snap.json`. Expected outputs written in this spec are illustrative; every case is "to record".
- **`no_std` Wasm target, zero external crates.** `kernel/` compiles to `wasm32-wasip2` with zero Wasm imports (EVOL D2) and to native `cargo test --lib`. `Cargo.lock` lists only `sentropic-bash-kernel`. No runtime npm dependency.
- **Budgeted allocation everywhere.** Allocate only through `kernel::mem::{Budget, KBox, KBytes, KChunks, KMap, KRc, KString, KVec, TryClone}` against `&Fiber.live` or `&Fiber.scratch`. No `std::collections`, infallible `Vec::push`, `.to_vec()`, `.to_owned()`, `alloc::format!` or `core::fmt` in new code. Every prospective growth (array element, listing buffer, read line, mapfile element) checks its cap **before** it mutates shell state, so a limit result leaves the shell reusable (S4).
- **Zero Rust recursion on shell nesting.** `eval`, `source`, `exec cmd`, `command cmd`, `builtin cmd` and the `mapfile -C` callback dispatch through `Vm.frames` exactly like an ordinary simple command; listings of nested values (namerefs, arrays) loop, never recurse. A Wasm `unreachable` trap on any input is an automatic S3 gate failure. Every new path that reads input (`read`, `mapfile`) suspends and resumes across `Step::OutOfFuel` and `Step::Host` (custom command stdin, host-mount `FsBatch`).
- **Never a host process (D9, S2).** `exec cmd`, `command cmd` and `builtin cmd` resolve only to kernel builtins, shell functions, kernel commands, registered custom commands and their `/bin/<n>` / `/usr/bin/<n>` stubs, through the L5 dispatch order (`spec/lots/L5.md` §5.13). Nothing in this lot spawns, `fork`s, or asks the host for a process; no new `HostReq` kind exists.
- **Kernel-only lot, frozen WIT.** `host/**`, `wit/**` and every JS file are read-only. L6a adds **0 B** to `B_cold`, `Z_cold`, `B_total`, `Z_total` and `T`. If a slice proves a host channel necessary, it stops and asks the conductor (`BR06a-EXn`, same rule as `spec/lots/L5.md` §1).
- **Do not re-specify L5.** Frames, the cell stack (`FuncFrame`, `SavedCell`), namerefs and their 100-link cap, the program stack (`ProgEnd`), `maxSourceDepth` for `source`/`eval`/trap handlers, the fd table (`FdTable`, `FdEntry`), persistent redirections of `exec` without a command word, the dispatch order, prefix assignments before special builtins and the `bash:builtin:*` hits are L5's (`spec/lots/L5.md` §4, §5.2, §5.5, §5.9, §5.10, §5.13). This spec references them by section and adds option surfaces only. A slice that finds an L5 mechanism missing or wrong reports it to the conductor and does not patch it silently.
- **Owner decisions to honour:** EVOL D1 (just-bash 3.6.0 is the authority), D4, D9, D23 (closed divergence list), the rows `V1`–`V16` of `DIVERGENCES.md` and the rows L5 registers, the decisions of `spec/lots/L5.md` §9, and the §9 decisions of this spec once taken.
- **No `/tmp` host writes, no Python, no attribution trailers.** JS test temp files live under repo-local `tmp/`. Commit with `.githooks` active (`git config core.hooksPath .githooks`).

---

## 2. Scope & PR-sized slice plan

L6a is 3 points, under the 8-point single-PR threshold, but the option surfaces of twelve builtins and their tests exceed one 1 500-line PR (L4 and L5 overran single-slice targets). L6a therefore plans **four** slices, each with a **1 300-line target and a 1 500-line hard cap**, tests included. A slice that would pass the cap splits before review, never after. Each slice keeps `make check` green, records its size and `M1` numbers (§8.3), and is reviewed by Carbon.

**Independence.** Slices L6a-1, L6a-2 and L6a-3 are mutually independent: each branches from `main` after L5, touches its own new module, only flips its own entries of the L5 builtin id table, and can merge in any order (a merge conflict on the id table is a one-line rebase). L6a-4 closes the lot and branches after the other three have merged.

**Slice exit rule.** A slice exits when every §6 case whose required features (§6.0 table) have all landed passes, and every other case is excluded in `test/parity/exclusions.json` as `pending-l6a-N` (another L6a slice not yet merged) or `pending-<lot>`. Each slice ships the caps and security tests of the limits it introduces (§7 gate 4). No test shim command is added for a missing command (conductor decision, as in L5).

**Entry prerequisite (all slices).** L5 (`L5-1` to `L5-6`) is merged, including the handoff of `spec/lots/L5.md` §8.4 item 4 (cell stack `declare_local`/`restore_frame`, nameref resolver, fd-table API `fd_dup`/`fd_close`/`fd_read`/`fd_write`/`alloc_fd_var`, program stack, builtin id table). The `l6a` group of each slice is recorded and committed by Room 1.

**What L5 leaves to L6a** (`spec/lots/L5.md` §2 "Out of scope", §5.2 item 7, §5.5 item 5, §5.10.5, §5.13 item 3): `declare -p/-f/-F/-g` and the listing formats, `local -p`, `export -p/-n/-f`, `readonly -p/-f`, `unset` and its cell-stack interplay, `unset -n`, `exec cmd args`, `command`, `builtin`, `read`, `mapfile`/`readarray`, and the remaining `eval`/`source` option rows (§5.9 of this spec). The L5 cases `l5/redir-loop-stdin-ownership` (37) and `l5/dispatch-command-builtin` (77) are `pending-l6a` and leave the exclusion list in L6a-3 and L6a-4.

### Slice L6a-1 (target `<= 1 300` lines) — Declaration builtins: options and listings
1. Shared option parser and value formatter of §4.2 and §4.3 (one module, `declare.rs`), replacing `DeclareFlags` and the silent-ignore path of `apply_declare_item` on `main`.
2. `declare`/`typeset` complete surface (§5.1), `readonly` (§5.3), `export` (§5.4), the listing forms of `local` (§5.2 items 5–6), and their error rows (§5.1.6, §5.2–§5.4).
3. Tests: `>= 25` native unit tests; caps tests for listings over `maxOutputSize` and array literals over `maxArrayElements`.

### Slice L6a-2 (target `<= 1 300` lines) — `unset`, `exec cmd`, `command`, `builtin`
1. `unset` with `-v`, `-f`, the `-n` diagnostic, array elements and the cell-stack interplay of `spec/lots/L5.md` §5.2 item 7 (§5.5).
2. `exec` with a command word (§5.6), `command` with `-p`, `-v`, `-V` (§5.7), `builtin` (§5.8), flipping their entries in the L5 builtin id table.
3. Tests: `>= 25` native unit tests; security tests proving zero host process requests (§7 gate 6).

### Slice L6a-3 (target `<= 1 300` lines) — `read` and `mapfile`/`readarray`
1. `read` with every option of §5.10, `IFS` field splitting, backslash processing, fd sources through the L5 fd table.
2. `mapfile`/`readarray` with every option of §5.11.
3. Tests: `>= 25` native unit tests; caps tests for input over `maxInputBytes`, a line over `maxStringLength`, and elements over `maxArrayElements` (§5.12).

### Slice L6a-4 (target `<= 800` lines) — `eval`/`source` option rows, cross-slice gates
1. The `eval` and `source` option and error rows L5 does not own (§5.9).
2. Cross-slice suites: coverage audit (gate 3), D4 re-entrancy additions (gate 5), security completion (gate 6), performance (gate 7), seeded fuzz (gate 9) over all §6 cases.
3. Tests: `>= 10` native unit tests.

### Out of scope for L6a
- The L5 mechanisms listed in §1 "Do not re-specify L5".
- `printf -v` (L9b), `test`/`[` beyond `main`, `getopts`, `let`, `shift`, `type`, `hash`, `help`, `caller`, `alias`/`unalias` and alias expansion, `compgen`/`complete`/`compopt` (L6b-1, L6b-2). `type` and `command -V` share one describer (§4.4) that L6a-2 lands and L6b-2 reuses.
- `bash`/`sh -c`, `xargs`, `find -exec`, `timeout`, `time` (L9a-2).
- Any host JavaScript change, WIT change, or new host request kind.

---

## 3. Allowed paths, read-only paths, divergences & merge order

### 3.1 Allowed paths (create or modify)
- New modules under `kernel/src/fiber/`: `declare.rs` (option parser, attribute changes, value formatter, listings; L6a-1), `unset.rs` (L6a-2), `describe.rs` (the `command -v`/`-V` describer shared later with `type`; L6a-2), `readin.rs` (`read`, `mapfile`, the line reader; L6a-3), and their `*_tests.rs`.
- `kernel/src/fiber/vm.rs` — only the `try_shell_builtin` arms and the builtin id table entries of the L6a builtins, the `exec cmd` / `command` / `builtin` dispatch arms, and the removal of `DeclareFlags` once `declare.rs` replaces it.
- `kernel/src/fiber/scope.rs`, `program.rs`, `fdtab.rs` (L5 modules) — only to call or expose the L5 handoff API (`spec/lots/L5.md` §8.4 item 4); a semantic change there is an L5 defect and goes to the conductor.
- `kernel/src/fiber/array.rs`, `vars.rs`, `split.rs` — only where listings, `unset` of elements and `read` field splitting reach them (`split.rs` keeps its L4 word-splitting behaviour; `read` adds its own splitter mode, §5.10.3).
- `kernel/src/fiber.rs` — only the `Fail` variants of §4.6 and their result mapping.
- `test/parity/l6a.test.mjs` and `test/l6a-*.test.mjs` (coverage, caps, perf, security, fuzz, reentrancy); `tools/run-tests.mjs` discovers them, so no `Makefile` edit.

### 3.2 Read-only paths
- `kernel/src/glob/**`, `kernel/src/regex/**`, `kernel/src/num/**`, `kernel/src/format/**`, `kernel/src/mem/**`, `kernel/src/fs.rs`, `kernel/src/limits.rs`, `kernel/src/shell.rs`, `kernel/src/cmd/**`, `kernel/src/glue/**`, `kernel/src/fiber/syntax/**`, `kernel/src/fiber/sites.rs` (new builtins stay indeterminate there, which fails closed).
- `wit/**`, `host/**`, `harness/**`, `tools/**`, `Makefile`, `package.json`, `Cargo.toml` profiles, `DIVERGENCES.md`, `test/cases/**`, `test/parity/exclusions.json`.

### 3.3 BR exceptions & prerequisites
- **BR exceptions:** none planned. A slice that must touch a read-only path declares `BR06a-EXn` in its `BRANCH.md` with reason, impact, byte cost and rollback, and waits for the conductor.
- **Prerequisites:** L5 merged (all six slices) with its `DIVERGENCES.md` rows registered; L4 (`ArrayStore`, `VarAttrs`, `split.rs`, `apply_var_attrs`), L1d (`hit_coverage`), L7a/L7b (VFS, host-mount `FsBatch` for `source` and `read -u` on file fds), L2 (path table and registered-command stubs).
- **Room 1 before each slice:** the slice's §6 group is recorded and committed, and the §9 rows it depends on are registered with their `exclusions.json` entries.

### 3.4 Divergences
- Existing rows `V1`–`V16` and the rows L5 registers stay as they are.
- New rows take **the next free `V` number at registration** (`V17` or later, after the L5 rows), never a number fixed in advance; `DIVERGENCES.md` is outside this spec branch, so each row is a conductor follow-up landed before the slice named in brackets branches. Rows proposed by this spec (labelled here, final only after §9):
  1. `upstream-defect` — `unset NAME` without `-f` removes the variable only, and removes a function `NAME` only when no variable `NAME` exists, as GNU bash does (§5.5 item 6; Q-U1; case 61) [L6a-2]. Dropped if the owner keeps parity.
  2. `upstream-defect` — `exec cmd args` ends the current shell (script, subshell, pipeline stage, `$(...)`) with the status of `cmd` once it returns, as GNU bash does without replacing any process (§5.6 item 3; Q-X1; case 62) [L6a-2]. Dropped if the owner keeps parity.
  3. `upstream-defect` — `mapfile -u FD` reads from fd `FD` of the L5 fd table instead of stdin (§5.11 item 4; Q-M1; case 63) [L6a-3]. Dropped if the owner keeps parity.
  4. `sandbox` — `export name+=value` checks `maxStringLength` before growing, like the other declaration builtins; the reference has no check on that path, so an over-cap append that succeeds there ends with the `maxStringLength` limit result here (conductor, S3 and S4; §5.4 item 7; caps test only, no oracle case) [L6a-1].
- `declare -f NAME` keeps the reference output (no function body is printed) unless the owner answers Q-F1 otherwise; that answer would add a fifth row.
- Any other difference from a recorded snapshot is a defect of L6a, not a divergence (EVOL D23).

---
---

