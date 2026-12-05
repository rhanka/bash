# Lot L6a — State-coupled builtins

**Size.** 3 points, Strong (plan §8 L6a, line 344).
**Builder.** Sonnet 5.5; fallback Gemini 4 Argon.
**Review.** Carbon, full review of every slice PR, dispatched only on a green `make check`.
**Branch.** `feat/l6a-builtins-state`, worktree `tmp/l6a-builtins-state` (landed as three independent-as-possible sequential PR slices `L6a-1`, `L6a-2`, `L6a-3`, each targeting `<= 1 300` changed lines with a `1 500`-line hard cap, every commit `<= 150` changed lines).
**Outcome.** All 12 state-coupled shell builtins (`declare`/`typeset`, `local`, `readonly`, `export`, `unset`, `eval`, `source`/`.`, `exec`, `command`, `builtin`, `read`, `mapfile`/`readarray` — 15 `bash:builtin:*` coverage names) and in-kernel execution of executable VFS user scripts run inside the `no_std` Rust/Wasm kernel with `just-bash@3.6.0` parity (plus explicit owner-decided `upstream-defect` and `sandbox` rows), pre-allocation limit checks (`S3`, `S4`), zero host-process spawning (`S1`, `S2`), **0 B** of host JavaScript, and `M1 <= 25.0 ms`.

---

## 1. Lane rules

- **Clean-room Room 2.** Room 2 builders and test writers MUST NOT read, import, execute, or cite `just-bash`, `tmp/refs/just-bash`, or `tmp/bench-engines/just-bash` (EVOL D20, Annex F). Every behavioural rule, option table, diagnostic string, exit code, limit check, and coverage trigger needed to build L6a is specified in this document, `spec/SPEC_EVOL_BASH_SANDBOX.md`, `spec/lots/L4.md`, `spec/lots/L5.md`, and the committed Room-1 snapshot files under `test/cases/`. Where a snapshot and prose in this document ever disagree on a parity case, the committed Room-1 snapshot wins and Room 2 reports the discrepancy to the conductor.
- **Oracle snapshots are Room 1 artifacts.** Room 1 records and commits every case of §6 (`test/cases/l6a/*.case.json` + `*.snap.json`) against `just-bash@3.6.0`, registers approved `DIVERGENCES.md` rows using the next free `V` number at registration, and updates `test/parity/exclusions.json` before the slice consuming them branches. Room 2 never hand-crafts, edits, or regenerates `.snap.json` files.
- **`no_std` Wasm target, zero external crates.** `kernel/` compiles to `wasm32-wasip2` with zero Wasm imports (EVOL D2, `S1`) and natively for `cargo test --lib`. `Cargo.lock` lists only `sentropic-bash-kernel`. `dependencies` stays empty across every `package.json`.
- **Budgeted pre-allocation everywhere (`S3`, `S4`).** All heap allocations go through `kernel::mem::{Budget, KBox, KBytes, KChunks, KMap, KRc, KString, KVec, TryClone}` against `&Fiber.live` or `&Fiber.scratch`. Every prospective string concatenation (`export +=`, `declare +=`, `local +=`, `readonly +=`, `eval` joined source, `source` / VFS script body, `read` / `mapfile` line accumulation) and every prospective array growth (`declare`/`local`/`readonly` array literals, `read -a`, `mapfile`) checks its limit **before** allocating or mutating persistent shell state, returning `Status::LimitExceeded` (`exit 126`) with `limit_name` set and leaving the `Bash` instance clean and reusable.
- **Zero Rust stack recursion on shell nesting.** `eval`, `source`/`.`, `exec`, `command`, `builtin`, and executable VFS user scripts run as explicit frames on `Vm.frames` (L5 §4.2–§4.3) and re-dispatch within the flat `Fiber::run_vm` loop. A Wasm `unreachable` trap on any input is an automatic `S3` gate failure.
- **Kernel-only lot, frozen WIT, zero JS bytes.** `host/**`, `wit/**`, `tools/**`, `Makefile`, and `kernel/src/limits.rs` are read-only. L6a adds **0 B** to `B_cold`, `Z_cold`, `B_total`, `Z_total`, and `T`.
- **Owner decisions honoured:** EVOL D1 (`just-bash@3.6.0` is the behavioural authority), D4 (fibers and in-kernel nesting), D6/D7 (budgeted memory and limit profiles), D9 (default-deny capabilities), D23 (closed divergence list), existing rows `V1`–`V16` of `DIVERGENCES.md`, L5 §3.4/§9 rows, and the §9 decisions of this spec.
- **Language & hygiene.** Code, comments, commits, PRs, and specs are in English; express uncertainty solely as `unverified`, `unknown`, `partial`, or "observed in reference, to confirm by snapshot" (`rules/MASTER.md`). Never write to host `/tmp`, never add `.py` files, and never add AI attribution trailers.

---

## 2. Scope, out-of-scope, L5 boundary & slice plan

### 2.1 Scope, entry & exit
- **Scope (`plan/PLAN_BASH_SANDBOX_V1.md` §8 L6a, line 344):** the 12 state-coupled shell builtins (15 `bash:builtin:*` names): `declare`/`typeset`, `local`, `readonly`, `export`, `unset`, `eval`, `source`/`.`, `exec`, `command`, `builtin`, `read`, and `mapfile`/`readarray`, together with in-kernel execution of executable VFS/host-mount user scripts (`Dispatch::Script`).
- **Entry:** Lot L5 (`L5-1` through `L5-6`) merged on `main`; this spec merged; §9 owner questions settled; Room-1 snapshots (`test/cases/l6a/`) and `DIVERGENCES.md` / `test/parity/exclusions.json` entries committed.
- **Exit:** Every `test/cases/l6a/` parity case passes with `0` failures; every expected-divergence case passes its direct assertion; both `pending-l6a` cases from L5 (`l5/redir-loop-stdin-ownership` #37 and `l5/dispatch-command-builtin` #77) are unexcluded and passing; every option row and every error row in §5 maps to at least one passing snapshot case in §6; all objective gates of §7 (`make check`, caps, security, perf, fuzz, `M1 <= 25.0 ms`) are green.

### 2.2 Exact boundary with L4 (on `main`) and L5 (`spec/lots/L5.md`)
L6a does **not** re-specify or rebuild L4 or L5 mechanisms; it consumes them directly:

| Mechanism | Owned by | Consumed / extended by L6a |
|---|---|---|
| Sparse `ArrayStore` (`ShellArray::Indexed(KVec<(u64, KBytes)>)`, `Assoc(KVec<(KBytes, KBytes)>)`), `VarAttrs`, literal assignment-builtin word-expansion rule (`local`, `declare`, `typeset`, `export`, `readonly`), `$_` array-name rule | L4 (`kernel/src/fiber/array.rs`, `vars.rs`, `vm.rs`) | L6a replaces the minimal `DeclareFlags` / `exec_assign_builtin` / `apply_declare_item` scaffolding in `vm.rs` with full option parsing, `+` attribute clearing, `-p`/`-f`/`-F`/no-arg listings, conversion checks, and `maxStringLength` pre-checks on `+=`. |
| `FuncFrame`, `SavedCell` dynamic-scope shadow/restore, `local` outside-function check, nameref chain resolver (`NAMEREF_MAX_CHAIN = 100`), `FUNCNAME` / `BASH_LINENO` / `BASH_SOURCE` | L5-1 (`spec/lots/L5.md` §4.2, §5.1–§5.5) | L6a adds `local -p` / no-arg scope listing, `declare -g`, and `unset`'s cell-stack interplay (same-frame value-unset vs deeper-frame dynamic cell-unset vs temp-env reveal). |
| Per-fiber `FdTable` (`std: [FdEntry; 3]`, `user: KVec<(u32, FdEntry)>`, `next_var_fd`), shared input read offsets (`pos: KRc<Cell<u64>>`), persistent `exec` with redirections only (`exec >f`, `exec 3<f`), `maxFileDescriptors` | L5-3 (`spec/lots/L5.md` §4.4, §5.10) | L6a adds `exec [--] cmd [args...]` (terminating the current script/subshell without firing `EXIT`), `read -u <fd>`, and `mapfile -u <fd>` reading and advancing `FdTable` offsets. |
| `Vm.cur: Option<KRc<Program>>`, `ProgEnd` (`Eval`, `Source`, `Trap`), `maxSourceDepth` enforcement on `source`, `eval` and traps, `return` from `source`, `break`/`continue` across `eval`, body/`eval`/`source` error containment | L5-1, L5-4, L5-5 (`spec/lots/L5.md` §4.3, §5.8.6, §5.9) | L6a adds `ProgKind::Script` (in-kernel VFS user scripts inside `SubshellEnd` under `maxSourceDepth`), `eval`/`source` option & pre-allocation text-cap edge cases, and stdin sharing/restoration across `eval` + `read`. |
| Dispatch precedence (`u8` builtin ID table, pre-function vs function vs post-function builtins, POSIX special-builtin prefix-assignment persistence, all 59 `bash:builtin:<name>` coverage hits) | L5-5 (`spec/lots/L5.md` §5.13) | L6a implements `command [-pVv]`, `builtin [--]`, `Dispatch::Script` execution (replacing the `127` stub at `vm.rs:2630`), and flips the remaining L6a entries in the dispatch table (`unset`, `command`, `builtin`, `read`, `mapfile`, `readarray`). |

### 2.3 Out of scope for L6a
- `test`/`[` full semantics, `getopts`, `let`, `shift`, `type`, `caller`, `pushd`/`popd`/`dirs`, `hash`, `help`, `wait`, `alias`/`unalias`, `compgen`/`complete`/`compopt`, and the 12 unimplemented builtins (`ulimit`, `umask`, `times`, `kill`, `jobs`, `fg`, `bg`, `disown`, `suspend`, `fc`, `history`, `enable`) — **Lot L6b** (`command -v`/`-V` in `L6a-2` exposes reusable keyword/builtin/PATH lookup helpers for `L6b` `type`).
- Standalone `printf -v` / `kernel/src/cmd/printf.rs` — **Lot L9b**.
- External `bash`/`sh -c`, `env`, `printenv`, `xargs`, `find -exec`, `timeout`, `time` commands — **Lot L9a-2**.
- Interactive readline editing (`read -e`, `-i`, prompt display `-p` on a TTY) — non-interactive sandbox parity only.
- Any modification to `host/**`, `wit/**`, `tools/**`, or `kernel/src/limits.rs`.

### 2.4 Slice plan & per-slice byte estimates

Each slice targets `<= 1 300` changed lines (`insertions + deletions`, tests included, hard cap `1 500`; split before review if approached). The three slices touch disjoint builtin families so `L6a-1`, `L6a-2`, and `L6a-3` have minimal code coupling; they land sequentially on `main` so each slice runs full Gate 10 `M1` pairs against the preceding `main`.

Byte estimates below are grounded in measured `wasm32-wasip2` core sizes after `wasm-opt --no-inline=* -Oz` (`GATE_L2.md` `d437ac9` and L5 §8.2, where net-new stateful builtins with option parsers and formatters average `3.0–5.5 KB` raw, and surface completions over existing L4/L5 cores average `1.5–2.0 KB` raw):

| Slice | Builtins & scope (builtin / command-name count) | Entry | Exit | Changed-line est. | Core Wasm est. / cap (raw / gzip) |
|---|---|---|---|---:|---:|
| **`L6a-1`** | **Declarations & `unset`** (`5` builtins / `6` names: `declare`/`typeset`, `local`, `readonly`, `export`, `unset`): extract `fiber/decl.rs` from `vm.rs`; full flag/print/filter/function-list surfaces, `+` attribute removal, array-kind conversion checks, `declared_unset` tracking, `export +=` `maxStringLength` pre-check, `unset` (`-v`, `-f`, variable-first rule, array subscripts, nameref target, local value-unset vs dynamic cell-unset vs temp-env reveal). | L5 merged; Group A + `L6a-1` Group D snapshots & `DIVERGENCES.md` rows committed. | Cases `1`–`16`, `40`, `42` (if `Q-L6a-1` approved), `45` green; `>= 35` new Rust unit tests; `L6a-1` caps & security tests green; `M1 <= 25.0 ms`. | ~1 100 (`<= 1 300`) | `+9.5 KB` est. (`<= +11 000 B` / `<= +4 000 B`) — 4 surface completions (~1.5 KB each) + 1 net-new `unset` (~3.5 KB) |
| **`L6a-2`** | **Dispatch, `exec`, `eval`/`source` surface & VFS scripts** (`5` builtins / `6` names: `exec`, `command`, `builtin`, `eval`, `source`/`.`, plus `Dispatch::Script`): `exec [--] cmd [args...]` ending current shell/subshell without `EXIT` trap; `command [-pVv]`; `builtin [--]`; `eval` & `source`/`.` option/error/text-cap edge cases; VFS/host-mount executable script runner (`SubshellEnd` + `ProgEnd(ProgKind::Script)` under `maxSourceDepth`, shebang-inert). | `L6a-1` merged (code-independent of `L6a-1`, sequenced for `M1` tracking); Group B + `L6a-2` Group D snapshots committed. | Cases `17`–`28`, `39`, `43`–`44` (per §9.2), `46`–`47` + L5 Case `77` green; `>= 25` new Rust unit tests; `L6a-2` caps & security tests green; `M1 <= 25.0 ms`. | ~950 (`<= 1 300`) | `+9.0 KB` est. (`<= +10 000 B` / `<= +3 500 B`) — 3 small dispatch builtins (~2.0 KB each) + `Dispatch::Script` (~2.0 KB) + `eval`/`source` polish (~1.0 KB) |
| **`L6a-3`** | **Stream input builtins & final lot gates** (`2` builtins / `3` names: `read`, `mapfile`/`readarray`): `fiber/read_builtin.rs` implementing `read` (`-r -d -n -N -a -u -t -p -s -e -i -P`, `IFS` field split & trailing-delimiter strip, `REPLY`, `FdTable` offset advance) and `mapfile`/`readarray` (`-d -n -O -s -t -u`, NUL truncation, sparse `ShellArray::Indexed` origin writes, `FdTable` offset advance), plus lot-wide perf, fuzz, security, and zero-`pending-l6a` parity audit. | `L6a-2` merged (code-independent of `L6a-1`; consumes L5 `FdTable`); Group C + `L6a-3` Group D snapshots committed. | All §6 cases (`1`–`48`) + L5 Cases `37` & `77` green (`0` `pending-l6a`); `>= 30` new Rust unit tests (cumulative `>= 90`); all §7 gates green; `M1 <= 25.0 ms`. | ~1 150 (`<= 1 300`) | `+9.0 KB` est. (`<= +10 000 B` / `<= +3 500 B`) — 2 net-new I/O builtins (`read` ~5.5 KB + `mapfile` ~3.5 KB sharing fd/delim helpers) |
| **Total** | **12 builtins (15 `bash:builtin:*` names) + VFS script runner** | L5 merged | 100% L6a parity & gates | ~3 200 across 3 PRs | **`+27.5 KB` est. (`<= +31 000 B` raw / `<= +11 000 B` gzip)** |

---

## 3. Allowed paths, read-only paths, divergences & merge order

### 3.1 Allowed paths (Room 2 create or modify)
- `kernel/src/fiber.rs` — any L6a `Fail` formatting extensions (`export`/`read`/`mapfile` string/element limit contexts) and declared-unset variable bookkeeping on `Fiber`.
- `kernel/src/fiber/vm.rs` — replace L4-1 `DeclareFlags`/`exec_assign_builtin`/`apply_declare_item` with calls into `decl.rs`, wire `unset`/`command`/`builtin`/`exec cmd`/`read`/`mapfile`/`Dispatch::Script` in `try_shell_builtin` and `invoke`, add `skip_exit_trap` flag to `unwind_exit` for `exec cmd`.
- New submodules under `kernel/src/fiber/`: `decl.rs` (`declare`/`typeset`, `local`, `readonly`, `export`, `unset`, shared quoting/printing), `dispatch_builtins.rs` (`exec cmd`, `command`, `builtin`, `Dispatch::Script`), `read_builtin.rs` (`read`, `mapfile`/`readarray`, `read`-mode `IFS` splitter), plus `*_tests.rs`.
- `kernel/src/fiber/scope.rs`, `program.rs`, `fdtab.rs` (created by L5), `array.rs`, `vars.rs`, `xform.rs` — targeted helpers for cell-unset vs value-unset, `ProgKind::Script`, `FdTable` slice/delimiter reads, `VarAttrs` removal, and shared `declare -p` quoting.
- `test/parity/l6a.test.mjs`, `test/l6a-coverage.test.mjs`, `test/l6a-caps.test.mjs`, `test/l6a-security.test.mjs`, `test/l6a-perf.test.mjs`, `test/l6a-fuzz.test.mjs` (auto-discovered by `tools/run-tests.mjs`; no `Makefile` edit).

### 3.2 Read-only paths
- `kernel/src/limits.rs`, `kernel/src/mem/**`, `kernel/src/glob/**`, `kernel/src/regex/**`, `kernel/src/num/**`, `kernel/src/format/**`, `kernel/src/fs.rs`, `kernel/src/shell.rs`, `kernel/src/cmd/**`, `kernel/src/glue/**`, `kernel/src/fiber/syntax/**`, `kernel/src/fiber/sites.rs`.
- `wit/**`, `host/**`, `harness/**`, `tools/**`, `Makefile`, `package.json`, `Cargo.toml`, `DIVERGENCES.md`, `test/cases/**`, `test/parity/exclusions.json`.

### 3.3 Prerequisites & BR exceptions
- **Prerequisites:** L3, L4 (`L4-1`–`L4-3`), L5 (`L5-1`–`L5-6`), L7a/L7b, L8a/L8b, L1d, L10a, and `build/wasm-opt` (`d437ac9`).
- **BR exceptions:** none planned. Any need to touch a read-only path stops the slice and requires an approved `BR06a-EXn` entry in `BRANCH.md` with rationale, byte impact, and rollback.

### 3.4 Divergences
- Existing rows `V1`–`V16` on `main` (and L5's 8 rows registered before L5 slices) remain unchanged.
- L6a registers its approved rows in `DIVERGENCES.md` (Room 1 / conductor follow-up before each slice branches), taking **the next free `V` number at registration** (never hardcoded in advance):
  1. `upstream-defect` — `exec [--] cmd [args...]` replaces the current shell execution like GNU `exit` (subsequent statements in the current script/subshell/stage/`$(...)` do not run, and the `EXIT` trap of that scope does not fire), instead of continuing the script after `cmd` or dropping `cmd` after `exec --` (§5.8, §9.1; Case `39`) [`L6a-2`].
  2. `upstream-defect` — `unset X` (without `-v` or `-f`) targets variable/array `X` first and unsets function `X` only when no variable `X` (set, array, or declared-unset) exists, as in GNU bash, instead of deleting both the variable and the function simultaneously (§5.5, §9.1; Case `40`) [`L6a-1`].
  3. `upstream-defect` — `mapfile -u <fd>` / `readarray -u <fd>` reads and advances descriptor `<fd>` in the fiber `FdTable` (matching `read -u <fd>`), instead of silently ignoring `-u <fd>` and reading fd `0`; `-C` and `-c` remain accepted and ignored (§5.12, §9.1; Case `41`) [`L6a-3`].
  4. Any row approved by the owner from §9.2 (`Q-L6a-1` `unset -n`, `Q-L6a-2` `command -v/-V` on `$PATH` VFS scripts and `-p`, `Q-L6a-3` `exec -c/-l/-a`).
  5. Confirm-only `sandbox` limit rows of §9.3 (`export +=` `maxStringLength`, `mapfile` `maxArrayElements` exit `126`, child VFS script `maxSourceDepth` exit `126`, `eval`/`source`/script pre-allocation `maxStringLength`/`maxSourceBytes` exit `126`).
- Any other observable difference from a recorded `just-bash@3.6.0` snapshot is a defect (EVOL D23).

---

