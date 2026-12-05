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

## 4. Exact interfaces, pre-allocation limits & sandbox rules

### 4.1 Consumed & extended kernel interfaces
```rust
// Existing on main (kernel/src/limits.rs, kernel/src/fiber/array.rs):
// I_SOURCE_BYTES = 0, I_CALL_DEPTH = 2, I_COMMAND_COUNT = 5, I_WORK_UNITS = 10,
// I_ARRAY_ELEMENTS = 23, I_FILE_DESC = 25, I_LIVE_BYTES = 26, I_INPUT_BYTES = 27,
// I_OUTPUT_SIZE = 29, I_STRING_LENGTH = 30; plus L5 I_SOURCE_DEPTH = 4 ("maxSourceDepth").

// Extended VarAttrs / ArrayStore (kernel/src/fiber/array.rs):
// Add `declared: KMap<KBytes, ()>` (or `VarAttrs::DECLARED = 1 << 6` + `INERT_NAMEREF = 1 << 7`)
// so `declare x` / `local x` (unset) is distinguished from never-declared `x` in `declare -p x`
// and `unset X` (variable-first check), with zero allocation at Fiber construction.

// Extended L5 ProgKind (kernel/src/fiber/program.rs):
enum ProgKind {
    Eval,
    Source { prior_params: Option<KVec<KBytes>> },
    Trap,
    Script, // L6a-2: child VFS user script inside SubshellEnd; counts against maxSourceDepth
}
```
- **Zero-allocation construction invariant:** `ArrayStore`, `FdTable`, and `Vm` allocate nothing new in `Shell::create` or `Fiber::spawn` (`M1` / `M2` invariant, L5 §4).

### 4.2 Limits — charged BEFORE allocation (`S3`, `S4`)
Every limit below is a deterministic `ExecResult` with `status: Status::LimitExceeded`, `exit: 126`, and `limit_name: Some(...)` (EVOL Annex B & D.2). Every check runs **before** allocating the target buffer or mutating persistent variable, array, or fd state, so a limit failure leaves prior shell bindings intact and the `Bash` instance reusable (`S4`):

1. **`read` and `mapfile` / `readarray` input size, line count, and work:**
   - **Per-line / record byte size (`maxStringLength`, `I_STRING_LENGTH`):**
     - In `read`: before appending `chunk` bytes to the current record buffer (across normal delimiter scan, `\<newline>` continuations, `-n <nchars>`, or `-N <nchars>`), check `line.len().saturating_add(chunk.len()) <= max_string_len`. Exceeding it returns `Fail::StringLength` (`exit 126`, `limit_name = "maxStringLength"`, `stderr = "bash: read: string length limit exceeded (<cap> bytes)\n"`) **before** advancing the fd offset or mutating any destination variable/array.
     - In `mapfile` / `readarray`: before allocating/pushing each retained record (after NUL truncation and optional `-t` delimiter retention), check `record_bytes <= max_string_len`. Exceeding it returns `Fail::StringLength` (`exit 126`, `limit_name = "maxStringLength"`, `stderr = "bash: mapfile: string length limit exceeded (<cap> bytes)\n"`) **before** mutating the destination array.
   - **Field / line element count (`maxArrayElements`, `I_ARRAY_ELEMENTS`):**
     - In `read` (both `read -a arr` and multi-variable `read v1 v2 ...`): each field produced by the `IFS` splitter checks `fields.len() < max_array_elems` before pushing (`Fail::Elements`, `exit 126`, `limit_name = "maxArrayElements"`, `stderr = "bash: array element limit exceeded (<cap>)\n"`).
     - In `mapfile` / `readarray`: each retained line checks `lines.len() < max_array_elems` while scanning, and when `origin > 0` (`-O`), the prospective distinct index count `|existing_indices(arr) ∪ {origin .. origin + lines.len()}|` (computed in `O(existing.len())` via binary search on sorted `ShellArray::Indexed` without building a hash set!) is checked `<= max_array_elems` **before** clearing or inserting into `arr`. Exceeding it returns `Fail::Elements` (`exit 126`, `limit_name = "maxArrayElements"`, `stderr = "bash: array element limit exceeded (<cap>)\n"`, §9.3 `sandbox` row).
   - **Total stream input & CPU work (`maxInputBytes`, `maxLiveBytes`, `maxWorkUnits`):**
     - Stdin and `<` / `<>` snapshots are already capped by `maxInputBytes` and `live` at fiber/redirection entry (L2 / L5 §4.4). Scanning input in `read` and `mapfile` (including skipped lines under `mapfile -s <count>`) charges `1` work unit per line/record plus `1` per `BYTE_CHUNK` scanned via `Fiber::charge_work` (`maxWorkUnits`, `exit 126`).

2. **Array growth & sparse huge indices (`a[999999999]` and `mapfile -O 4000000000`):**
   - Reuse the L4 sparse-array representation (`ShellArray::Indexed(KVec<(u64, KBytes)>)`, `kernel/src/fiber/array.rs` lines 262–343, `spec/lots/L4.md` §4.3 & §5.5):
     - Indexed arrays store **only populated `(u64, KBytes)` pairs** in strictly ascending `u64` order, NEVER dense `0..=max_index` slots.
     - `a[999999999]=val` (via `declare`, `typeset`, `local`, `readonly`, or subscript assignment) and `mapfile -O 4000000000 arr` store `(999_999_999, val)` and `(4_000_000_000 + j, line_j)` in `O(populated_len)` memory and `O(log populated_len)` lookup.
     - `maxArrayElements` (`1_000_000` in `normal`/`contain`, `100_000` in `hardened`/`micro`) bounds **`v.len()` (the number of populated elements in that array)**, NOT `max_index`! Overwriting an existing index (`Ok(pos)` in binary search) checks `maxStringLength` on the new/appended value and charges `live` delta without incrementing element count; inserting a new index (`Err(pos)`) checks `v.len() as u64 < max_elems` **before** `try_reserve(1)`.
     - Index domain bound: indexed subscripts and `mapfile -O <origin>` accept `0 ..= crate::num::MAX_SAFE_INT as u64` (`9_007_199_254_740_991`). For `mapfile -O`, if `origin` is negative, exceeds `MAX_SAFE_INT`, or `origin.saturating_add(lines.len().saturating_sub(1) as u64) > MAX_SAFE_INT as u64`, `mapfile` fails before mutating `arr` with `mapfile: invalid array origin\n` (`exit 1`, recoverable; `0` lines read at `origin == MAX_SAFE_INT` still succeeds).
     - Transactional batch assignment: `declare`/`local`/`readonly` `a=(...)` and `a+=(...)` check prospective distinct element count `<= maxArrayElements`, each element `<= maxStringLength`, and snapshot/rollback on mid-expansion failure exactly as `vm.rs:2017–2035` does today (`S4`).

3. **String length on `export +=` (and `declare`/`local`/`readonly` `+=`) and on `eval` / `source` / VFS script text:**
   - **Scalar/element `+=` across all four declaration builtins (`export`, `declare`/`typeset`, `local`, `readonly`):**
     - Before allocating the concatenated `KBytes`, compute `prospective = existing.len().saturating_add(rhs.len())` (after case modification; for `-i` integer variables in `declare +=`, arithmetic addition produces a bounded JS number string `<= 32` B). If `prospective > maxStringLength`, fail immediately with `Fail::StringLength` (`exit 126`, `limit_name = "maxStringLength"`, `stderr = "bash: <builtin_ctx>: string length limit exceeded (<cap> bytes)\n"`, leaving the variable's prior value and export/readonly flags untouched; §9.3 `sandbox` row for `export +=`).
   - **`eval`, `source`/`.`, and child VFS script source text:**
     - **`eval`:** sum `total_utf8 = eval_args.iter().map(|a| a.len() as u64).sum::<u64>() + eval_args.len().saturating_sub(1) as u64` **before** allocating the space-joined buffer. Check in order:
       1. `total_utf8 <= maxStringLength` -> else `Fail::StringLength` (`exit 126`, `limit_name = "maxStringLength"`);
       2. `total_utf8 <= maxSourceBytes` (`I_SOURCE_BYTES`) -> else source-bytes limit (`exit 126`, `limit_name = "maxSourceBytes"`, `stderr = "bash: script input size limit exceeded (<cap> bytes)\n"`, EVOL D1);
       3. UTF-16 code-unit length `<= 1_000_000` -> else syntax error (`exit 2`, EVOL D1).
     - **`source` / `.` and child VFS user scripts (`Dispatch::Script`):** inspect VFS `stat.size` (or enforce `max_bytes = maxStringLength.min(maxSourceBytes)` during chunked `VfsAccess::read_all` on host mounts) **before** allocating the `Program.source` buffer in `live`:
       1. If `size > maxStringLength`, return `Fail::StringLength` (`exit 126`, `limit_name = "maxStringLength"`);
       2. If `size > maxSourceBytes`, return source-bytes limit (`exit 126`, `limit_name = "maxSourceBytes"`);
       3. Reserve `size` against `&self.live` (`maxLiveBytes`, `exit 126`, `limit_name = "maxLiveBytes"`);
       4. UTF-16 code-unit length `<= 1_000_000` -> else syntax error (`exit 2`).

4. **Introspection output (`declare`, `declare -p`, `declare -f`, `declare -F`, `local -p`, `export -p`, `readonly -p`):**
   - Format line-by-line directly through `Fiber::write_out(Chan::Stdout, ...)` (checking `out_len_ok` / `Fail::Output` -> `exit 126`, `limit_name = "maxOutputSize"` on each line and charging `1` work unit per variable visited), never concatenating the entire environment into one heap string first.

### 4.3 Sandbox rules (`S1`, `S2`, `S7`, `S10`, `S11`)
1. **`exec` never spawns a host process.** The Wasm component has zero imports (`S1`) and no host request exists for process execution (`HostReq` in `fiber.rs:73–93` has no spawn variant). `exec` with redirections only mutates the fiber's `FdTable`; `exec [--] cmd [args...]` dispatches `cmd` strictly inside the kernel (builtin, registered kernel command, granted custom command via `HostReq::Custom`, or executable VFS/host-mount script) and then unwinds the current shell/subshell execution (§5.8).
2. **`command -v` / `command -V` and `builtin` resolve only sandbox entities.**
   - `builtin [--] name` checks membership exclusively against the kernel's static 59-entry shell-builtin table (`COVERAGE_FEATURES` `bash:builtin:*`), never consulting functions, `$PATH`, VFS files, custom commands, or the host.
   - `command -v` and `command -V` consult only shell aliases (once L6b lands), the 21 shell keywords, the 59 shell builtins, defined shell functions in `Vm.functions`, registered kernel/custom commands in `Shell`, and executable files (`mode & 0o111 != 0`, non-directory) inside the fiber's `Vfs` (or a host mount only when `G_HOST_FS` is explicitly granted). Neither host `$PATH` nor host OS binaries are ever visible or probed (`S2`, `S7`).
3. **Executable VFS user scripts run in-kernel on `Vm.frames` under `maxSourceDepth`, never consulting a shebang.**
   - When `explicit_path` (`/` in command name) or `find_command` (`$PATH` or `command -p` `/usr/bin:/bin`, plus `Shell.paths` hash cache) resolves `Dispatch::Script` (regular file, `mode & 0o111 != 0`, not a `/bin/<n>` or `/usr/bin/<n>` stub of an active registered/custom command):
     1. Check `source_depth < maxSourceDepth` **before** reading the file; if exceeded, return `Status::LimitExceeded` (`exit 126`, `limit_name = "maxSourceDepth"`, `stderr = "bash: <script_path>: maximum nesting depth (<cap>) exceeded, increase executionLimits.maxSourceDepth\n"`, §9.3 `sandbox` row).
     2. Read the file from `Vfs` (or resumably via `HostReq::FsBatch` when under a granted host mount), enforcing the pre-allocation byte caps of §4.2 item 3.
     3. **Never inspect, parse, stat, or invoke a `#!` shebang interpreter line.** A leading `#!...` line (whether `#!/bin/bash`, `#!/usr/bin/env python3`, `#!/nonexistent/interp -x`, or `#!` without a newline) is lexed by L3 as an ordinary `#` comment, preserving exact 1-based `$LINENO` values on subsequent lines and never attempting to resolve the interpreter path in the VFS or on the host.
     4. Push `Frame::SubshellEnd` (isolating `env`, `arrays`, `opts`, `shopt`, `cwd`, `functions`, `FdTable` with shared input offsets, `loop_depth = 0`, and a fresh `bash_pid` from `next_virtual_pid`, while clearing inherited `FuncFrame` scope visibility so top-level `local` and `return` inside the child script behave as top-level script statements) and `Frame::ProgEnd { prior: cur_prog, kind: ProgKind::Script }` (incrementing `source_depth`, setting `$0` to `resolved_path`, `BASH_SOURCE` context to `resolved_path`, and `Fiber.params` `$1..$N`, `$#`, `$@`, `$*` to `args`).
     5. Parse with L3 and run statements on the flat `Vm.frames` loop. `exit [n]` (or `exec cmd` inside the child script) unwinds to `SubshellEnd` and returns that status to the parent script; a parse error prints `bash: <resolved_path>: Parse error at <L>:<C>: <msg>\n` (or lexer message) with exit `1` (`2` on >1M UTF-16 code units) and returns to the parent script.

---

## 5. Per-builtin behavioural specification (options & errors)

### 5.0 Evidence basis & quoting conventions

**Basis tags (required on every option and error row):**
- `ref-test`: directly exercised and asserted in the reference's `3.6.0` test suite; still subject to Room-1 snapshot recording under `test/cases/l6a/` before `L6a-1` branches.
- `ref-code`: read directly from the reference `3.6.0` implementation without a dedicated reference unit test on that exact branch — **observed in reference, to confirm by snapshot**.
- `unverified`: inferred across interacting reference subsystems without an isolated test — **observed in reference, to confirm by snapshot**.

Every option row and every error row below names the §6 oracle case(s) (`l6a/<slug>`, numbered `1`–`48`, or an L5 case) that pin it.

**Shared output-quoting formats (`xform.rs` / `decl.rs`, `ref-code`, observed in reference, to confirm by snapshot):**
1. **ANSI-C control-byte quoting (`$'\a\b\t\n\v\f\r\e\'\\\NNN'`):** triggered iff a value contains any ASCII control byte (`0x00..=0x1f` or `0x7f`). Escapes `0x07 -> \a`, `0x08 -> \b`, `0x09 -> \t`, `0x0a -> \n`, `0x0b -> \v`, `0x0c -> \f`, `0x0d -> \r`, `0x1b -> \e`, `0x27 -> \'`, `0x5c -> \\`, and any other byte `< 0x20` or `0x7f` as 3-digit octal `\NNN`; printable ASCII and UTF-8 bytes `>= 0x80` are emitted raw.
2. **Double-quoted declaration value** (used by `declare -p` scalars, `export`/`export -p`, and indexed-array elements in `declare -p` / `declare -a`): ANSI-C `$'...'` if any control byte is present; otherwise `"..."` escaping `\`, `"`, `$`, and `` ` `` with `\`.
3. **Shell-word value** (used by bare `declare`/`typeset` with no args and associative-array values in `declare -p` / `declare -A`): ANSI-C `$'...'` if any control byte is present; `''` if empty; unquoted if every byte is in `[a-zA-Z0-9_/.:\-@%+,=]`; otherwise single-quoted `'...'` with `'` escaped as `'\''`.
4. **Associative-array key in `declare -p` / `declare -A`:** always single-quoted `'...'` with `'` escaped as `'\''`.

---

### 5.1 `declare` and `typeset` (Slice `L6a-1`)

`declare` and `typeset` share identical semantics and diagnostics (including the reference quirk where invalid options and invalid scalar identifiers report `bash: typeset: ...` even when invoked as `declare`, while `-p`, `-n`, and array-conversion diagnostics report `bash: declare: ...`). Inside a function (`call_depth > 0` and not cleared by a child script), `declare`/`typeset` without `-g` binds in the innermost `FuncFrame` cell stack (`L5` §5.2). Option scanning inspects every argument before `--` (options may follow operands unless `--` appeared); `-` and `+` of length `1` are no-op flag words; bundled flags (`-arx`, `+nx`) are scanned left-to-right.

#### 5.1.1 Option table (`declare` / `typeset`)

| Option | Behaviour in `just-bash 3.6.0` | Basis | Case(s) |
|---|---|---|---|
| *(no options, no operands)* | Lists all set scalar variables (excluding `BASH_*` names and excluding indexed/associative arrays) sorted in UTF-8 byte order as `<name>=<shell_word_val>\n`; exit `0`. Observed in reference, to confirm by snapshot. | `ref-code` | `1` |
| `-p` *(no operands)* | Prints all set scalars (excluding `BASH_*`; declared-but-unset scalars omitted) and all arrays (empty or non-empty) sorted by name: scalars as `declare <flags> <name>=<dq_val>\n` (`<flags>` is `--` or `-` + subset of `ilnrux` in exact order `i l n r u x`), indexed arrays as `declare -a <name>=()` or `declare -a <name>=([idx]=<dq_val> ...)`, assoc arrays as `declare -A <name>=()` or `declare -A <name>=(['key']=<shell_word_val> ...)`. When combined with `-a`, `-A`, `-r`, `-x`, or `-n`, intersects all active filters (logical AND). Exit `0`. Observed in reference, to confirm by snapshot. | `ref-code` | `1`, `2` |
| `-p <name...>` | Prints each named variable in `-p` format; a scalar declared via `declare x` or `local x` with no value prints `declare <flags> <name>\n` (no `=`). Missing names emit `bash: declare: <name>: not found\n` on stderr and set final exit status to `1` while continuing remaining names. Observed in reference, to confirm by snapshot. | `ref-code` | `1`, `5` |
| `-a` | With no operands and no `-p`: lists all indexed arrays sorted by name in `declare -a` format, exit `0`. With operands: declares/converts to indexed array (`a=()`, `a=(...)`, `a+=(...)`, `a[i]=v`, bare `a`). Observed in reference, to confirm by snapshot. | `ref-code` | `2` |
| `+a` | Suppresses array-literal parsing on `name=(...)` and `name+=(...)` operands of that command, storing `(...)` as a literal scalar string; bare `declare +a arr` without `=` leaves existing array elements intact. Observed in reference, to confirm by snapshot. | `ref-code` | `3` |
| `-A` | With no operands and no `-p`: lists all associative arrays sorted by name in `declare -A` format, exit `0`. With operands: declares associative array (`['k']=v` keyed form or alternating `(k1 v1 k2 v2)` form). Observed in reference, to confirm by snapshot. | `ref-code` | `2` |
| `-i` / `+i` | `-i` sets `INTEGER` (`VarAttrs::INTEGER`): scalar `=` evaluates RHS as arithmetic (parse error -> `"0"`); scalar `+=` parses existing and evaluated RHS in base 10 and stores their integer sum. `+i` is accepted and silently ignored (does not clear `INTEGER` in `3.6.0`). Observed in reference, to confirm by snapshot. | `ref-code` | `3` |
| `-l` / `-u` | `-l` sets `LOWER` and clears `UPPER`; `-u` sets `UPPER` and clears `LOWER`; transforms assigned/appended values (scalar or `arr+=str` element `0`). (`+l` and `+u` are invalid options, exit `2`.) Observed in reference, to confirm by snapshot. | `ref-code` | `3`, `5` |
| `-r` / `+r` | `-r` marks target variable `READONLY` after applying any assignment; filters `-p` when no operands. `+r` is accepted and silently ignored (never clears `READONLY`). Observed in reference, to confirm by snapshot. | `ref-code` | `2`, `3`, `5` |
| `-x` / `+x` | `-x` marks target `EXPORTED` (scoped to `FuncFrame` if variable is local and was not already exported); filters `-p` when no operands. `+x` removes `EXPORTED` while preserving value (and prevents `set -a` auto-export on that command; `declare +x k=v` assigns `v` and unexports `k`). Observed in reference, to confirm by snapshot. | `ref-code` | `2`, `3` |
| `-n` / `+n` | `-n` sets `NAMEREF` (`L5` §5.5): `declare -n r=target` stores `target` without dereferencing; `declare -n r` marks `r` (marking `r` inert if its existing non-empty value is not `ident` or `ident[sub]`). `+n` clears `NAMEREF`, keeping the target name string as `r`'s scalar value. Observed in reference, to confirm by snapshot. | `ref-code` | `3`, `5` |
| `-g` | Inside a function, declares/mutates in global shell scope rather than pushing a `SavedCell` onto `FuncFrame`. Outside a function, no-op. (`+g` is an invalid option, exit `2`.) Observed in reference, to confirm by snapshot. | `ref-code` | `4`, `5` |
| `-f` / `+f` | `-f` with no operands lists all defined functions sorted by name as `<name> ()\n{\n    # function body\n}\n` (parity decision, §9.1), exit `0`. `-f <fn...>` outputs nothing to stdout and exits `0` iff every named function exists, else `1`. `+f` is accepted and ignored. Observed in reference, to confirm by snapshot. | `ref-code` | `4` |
| `-F` / `+F` | Checked before `-f` if both given. `-F` with no operands prints `declare -f <name>\n` for each defined function sorted by name, exit `0`. `-F <fn...>` prints `<name>\n` (no `declare -f ` prefix) for each existing function, nothing on stderr for missing ones, and exits `0` iff all exist, else `1`. `+F` is accepted and ignored. Observed in reference, to confirm by snapshot. | `ref-code` | `4` |
| `--` | Ends option scanning; all subsequent arguments are treated as variable/function operands. Observed in reference, to confirm by snapshot. | `ref-code` | `3`, `5` |

#### 5.1.2 Error table (`declare` / `typeset`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case(s) |
|---|---|---:|---|---|---|
| Unknown `-<X>` option (outside `a A i l u r x n p f F g`) | `bash: typeset: -<X>: invalid option\n` | `2` | Recoverable | `ref-code` (observed in reference, to confirm by snapshot) | `5` |
| Unknown `+<X>` option (outside `a n x r i f F`, e.g. `+A`, `+l`, `+u`, `+g`, `+z`) | `bash: typeset: +<X>: invalid option\n` | `2` | Recoverable | `ref-code` (observed in reference, to confirm by snapshot) | `5` |
| Invalid variable identifier (`declare 1a`, `declare a-b=1`) | ``bash: typeset: `<name>': not a valid identifier\n`` | `1` | Recoverable (continues operands) | `ref-code` (observed in reference, to confirm by snapshot) | `5` |
| Invalid nameref target (`declare -n r=@`, `declare -n r=1`) | ``bash: declare: `<target>': invalid variable name for name reference\n`` | `1` | Recoverable (continues operands) | `ref-code` (observed in reference, to confirm by snapshot) | `5` |
| `declare -p <name>` when `<name>` is neither set, array, nor declared-unset | `bash: declare: <name>: not found\n` | `1` | Recoverable (continues operands) | `ref-code` (observed in reference, to confirm by snapshot) | `5` |
| `declare -f <fn>` or `declare -F <fn>` when `<fn>` is undefined | *(empty)* | `1` | Recoverable | `ref-code` (observed in reference, to confirm by snapshot) | `4` |
| Converting non-empty indexed array to associative (`declare -A idx_arr` or `declare -A idx_arr=(...)`) | `bash: declare: <name>: cannot convert indexed to associative array\n` | `1` | Recoverable (continues operands) | `ref-code` (observed in reference, to confirm by snapshot) | `5` |
| Assigning array literal to existing associative array without `-A` (`declare assoc=(...)` or `declare -a assoc=(...)`) | `bash: declare: <name>: cannot convert associative to indexed array\n` | `1` | Recoverable (continues operands) | `ref-code` (observed in reference, to confirm by snapshot) | `5` |
| Assigning (`=`, `+=`, `=(...)`, `+=(...)`, `[i]=`) to a `readonly` variable | `bash: <name>: readonly variable\n` | `1` | **Fatal** (aborts script/subshell) | `ref-code` (observed in reference, to confirm by snapshot) | `5` |
| `+=` or array literal exceeds `maxStringLength` | `bash: <ctx>: string length limit exceeded (<cap> bytes)\n` | `126` | `LimitExceeded` (`maxStringLength`) | `ref-code` (observed in reference, to confirm by snapshot) | `45` |
| Array literal / append exceeds `maxArrayElements` | `bash: array element limit exceeded (<cap>)\n` | `126` | `LimitExceeded` (`maxArrayElements`) | `ref-code` (observed in reference, to confirm by snapshot) | `45` |

---

### 5.2 `local` (Slice `L6a-1`)

L5-1 (`spec/lots/L5.md` §5.2) provides `FuncFrame.cells`, the outside-function guard, `local -a`/`-n`, and the ignored-flag quirk (`-r -i -x -A -l -u` accepted without effect). L6a completes `-p` / no-argument listing, `+=` / `+=(...)` / `[idx]=` pre-allocation checks, and local declared-unset tracking for `declare -p` and `unset`.

#### 5.2.1 Option table (`local`)

| Option | Behaviour in `just-bash 3.6.0` | Basis | Case(s) |
|---|---|---|---|
| *(no operands, with or without `-p`)* | Lists variables declared local in the **innermost** `FuncFrame` that currently hold a set scalar value, sorted by name, as `<name>=<raw_value>\n` (unquoted raw value, no `declare` prefix); exit `0`. Observed in reference, to confirm by snapshot. | `ref-code` | `6` |
| `-p` *(with operands, e.g. `local -p x=1`)* | Flag is accepted and ignored; operands are processed as ordinary `local` declarations. Observed in reference, to confirm by snapshot. | `ref-code` | `6` |
| `-a` | Declares indexed array(s) in the innermost `FuncFrame` (`local -a arr` clears/initializes empty indexed array in local cell; `local -a arr=(...)`). Observed in reference, to confirm by snapshot. | `ref-code` | `6` |
| `-n` | Declares nameref (`VarAttrs::NAMEREF`); validates non-empty target syntax on `local -n r=target`. Observed in reference, to confirm by snapshot. | `ref-code` | `6`, `7` |
| Any other `-<chars>` word without `=` (including `--`, `-r`, `-i`, `-x`, `-A`, `-l`, `-u`, `-g`, `-z`) | Accepted: `n`, `a`, `p` are extracted and all other flag characters (including `-` in `--`, so `--` does not terminate option scanning for a following `-flag` word) are silently ignored (`L5` §5.2 item 3). Observed in reference, to confirm by snapshot. | `ref-code` | `6` |

#### 5.2.2 Error table (`local`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case(s) |
|---|---|---:|---|---|---|
| Invoked outside any function (including top-level `(local x)` or top-level of a child VFS script) | `bash: local: can only be used in a function\n` | `1` | Recoverable | `ref-test` | `7` |
| Invalid identifier (`local 1x=3`, `local 1x`, `local +x`) | ``bash: local: `<arg>': not a valid identifier\n`` | `1` | Recoverable (continues operands) | `ref-code` (observed in reference, to confirm by snapshot) | `7` |
| Invalid nameref target (`local -n r=@`) | ``bash: local: `<target>': invalid variable name for name reference\n`` | `1` | Recoverable (continues operands) | `ref-code` (observed in reference, to confirm by snapshot) | `7` |
| Assigning (`=`, `+=`, `=(...)`, `+=(...)`, `[i]=`) to a `readonly` variable | `bash: <name>: readonly variable\n` | `1` | **Fatal** | `ref-code` (observed in reference, to confirm by snapshot) | `7` |
| `local x+=val` or `local a=(...)` exceeds `maxStringLength` / `maxArrayElements` | `bash: <ctx>: string length limit exceeded (<cap> bytes)\n` / `bash: array element limit exceeded (<cap>)\n` | `126` | `LimitExceeded` | `ref-code` (observed in reference, to confirm by snapshot) | `45` |

---

### 5.3 `readonly` (Slice `L6a-1`)

#### 5.3.1 Option table (`readonly`)

| Option | Behaviour in `just-bash 3.6.0` | Basis | Case(s) |
|---|---|---|---|
| *(no operands)* or `-p` *(no operands)* | Lists all set scalar variables carrying `VarAttrs::READONLY` sorted by name as `declare -r <name>="<escaped>"\n` (where `\` -> `\\` and `"` -> `\"`); exit `0`. Observed in reference, to confirm by snapshot. | `ref-code` | `8` |
| `-a` / `-A` | Accepted; with no operands falls through to the readonly listing; with operands marks assigned scalar/array `READONLY` (`readonly a=(1 2)` or `readonly -A m=([k]=v)`). Observed in reference, to confirm by snapshot. | `ref-code` | `8` |
| `--` | Ends option scanning; all subsequent words are operands. Observed in reference, to confirm by snapshot. | `ref-code` | `8` |
| Other `-<opt>` before `--` (e.g. `-f`, `-z`) | Silently skipped during option scan (words starting with `-` before `--` are ignored); with no remaining operands prints the readonly listing, exit `0`. Observed in reference, to confirm by snapshot. | `ref-code` | `8` |
| Operands `NAME`, `NAME=v`, `NAME+=v`, `NAME=(...)`, `NAME+=(...)`, `NAME[i]=v` | `NAME` alone marks `NAME` readonly (even if unset or already readonly). Forms with values check `READONLY` first, assign/append (enforcing `maxStringLength` and `maxArrayElements` before mutation), then set `READONLY`. Observed in reference, to confirm by snapshot. | `ref-code` | `8`, `9` |

#### 5.3.2 Error table (`readonly`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case(s) |
|---|---|---:|---|---|---|
| Reassigning or appending (`=`, `+=`, `=(...)`, `+=(...)`, `[i]=`) to an already-`readonly` variable | `bash: <name>: readonly variable\n` | `1` | **Fatal** (in POSIX and default mode alike) | `ref-code` (observed in reference, to confirm by snapshot) | `9` |
| Invalid identifier operand (e.g. `readonly 1bad=x`, `readonly +r`) | Reference `3.6.0` lacks an identifier check in `readonly` and inserts into the shell environment while setting `VarAttrs::READONLY` (`unverified`: observed in reference, to confirm by snapshot `l6a/readonly-errors`; Room 2 matches the recorded snapshot). | `0` (`unverified`) | — | `unverified` (observed in reference, to confirm by snapshot) | `9` |
| `readonly x+=val` / array literal exceeds `maxStringLength` or `maxArrayElements` | `bash: <ctx>: string length limit exceeded (<cap> bytes)\n` / `bash: array element limit exceeded (<cap>)\n` (`sandbox` `S-L6a-1` unifies `maxStringLength` tag across `+=`) | `126` | `LimitExceeded` | `ref-code` (`sandbox`, §9.3) | `45` |

---

### 5.4 `export` (Slice `L6a-1`)

#### 5.4.1 Option table (`export`)

| Option | Behaviour in `just-bash 3.6.0` | Basis | Case(s) |
|---|---|---|---|
| *(no operands)* or `-p` *(no operands, without `-n`)* | Lists all exported scalar variables that currently hold a set value (`BASH_ALIAS_*` names excluded) sorted by name as `declare -x <name>=<dq_val>\n`; exit `0`. | `ref-test` | `10` |
| `-n` | Un-exports each operand while keeping its value (`export -n FOO`); `export -n FOO=bar` checks readonly, sets `FOO=bar`, and removes `EXPORTED`. `export -n` with zero operands does nothing and exits `0`. (`ref-test` for `export -n FOO`; `=bar` and 0-arg behaviour `ref-code`, observed in reference, to confirm by snapshot.) | `ref-test` / `ref-code` | `10`, `11` |
| `--` | Ignored as an option marker (`export -- FOO=bar` exports `FOO`). Note: in `3.6.0` `--` does not stop a later `-n`/`-p` from being recognised, and any other `-<X>` word (e.g. `export -z`) is treated as an operand and rejected as `not a valid identifier`. Observed in reference, to confirm by snapshot. | `ref-code` | `11` |
| Operands `NAME`, `NAME=v`, `NAME+=v` | `NAME` without `=` creates `NAME=""` if unset (`ref-test`) and sets `EXPORTED`. `NAME=v` and `NAME+=v` check `READONLY`, check `maxStringLength` **before** allocation (§4.2 item 3), set/append `NAME`, and set `EXPORTED`. | `ref-test` / `ref-code` | `10`, `11`, `45` |

#### 5.4.2 Error table (`export`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case(s) |
|---|---|---:|---|---|---|
| Invalid identifier (`export 1a=b`, `export a-b`, `export -z`) without `-n` | ``bash: export: `<arg>': not a valid identifier\n`` | `1` | Recoverable (continues remaining operands; fatal in `set -o posix`) | `ref-code` (observed in reference, to confirm by snapshot) | `11` |
| Invalid identifier under `export -n` (`export -n 1a FOO`) | ``bash: export: `<arg>': not a valid identifier\n`` | `1` | Recoverable, **stops immediately** (later operands on the same `export -n` command are not unexported) | `ref-code` (observed in reference, to confirm by snapshot) | `11` |
| Assigning/appending (`=`, `+=`) to a `readonly` variable | `bash: <name>: readonly variable\n` | `1` | **Fatal** | `ref-code` (observed in reference, to confirm by snapshot) | `11` |
| `export NAME+=value` exceeds `maxStringLength` (**sandbox limit, §9.3**) | `bash: export: string length limit exceeded (<cap> bytes)\n` | `126` | `LimitExceeded` (`maxStringLength`, checked before allocation) | `ref-code` (diverges as `sandbox`, §9.3) | `45` |

---

### 5.5 `unset` (Slice `L6a-1`)

#### 5.5.1 Variable-first rule, scoping & subscript rules
1. **Default target order (owner decision, §9.1 `upstream-defect`, Case `40`):** When neither `-v` nor `-f` is active, `unset <name>` checks whether `<name>` is a nameref or an existing variable (set in `env`, present in `ArrayStore.arrays`, or marked declared-unset in local/global scope). If so, it unsets **only** that variable (leaving any function `<name>` intact!). Only when no such variable exists does `unset <name>` remove `Vm.functions[<name>]`. (`just-bash 3.6.0` deleted both the variable and any same-named function simultaneously.)
2. **Nameref interplay:** Without `-n`, if `<name>` has `VarAttrs::NAMEREF` and resolves to a non-empty target `T != <name>`, `unset` operates on `T` (keeping `<name>` as a nameref). If `Q-L6a-1` (`unset -n`, §9.2) is approved, `unset -n <name>` clears `NAMEREF` and unsets `<name>` itself without dereferencing.
3. **Local cell-stack & temp-env interplay (`ref-code`, observed in reference, to confirm by snapshot):**
   - **Same-frame `unset` (value-unset):** When `<target>` was declared `local` in the **current** `FuncFrame` (`declaring_depth == call_depth`), `unset` deletes its scalar/array value and `EXPORTED` attribute while keeping its `SavedCell` in `FuncFrame` (`ref-test` for basic local unset; outer global stays hidden until `FuncFrame` returns, then restores — unless a prefix temp-env binding on the function was read/mutated prior to `local`, in which case popping reveals that temp-env value).
   - **Cross-frame `unset` (dynamic cell-unset):** When `unset <target>` runs inside a deeper callee (`declaring_depth < call_depth`), it pops the innermost `SavedCell` for `<target>`, immediately restoring and exposing the next outer scope's value (caller's local or global; if all local cells are popped, any prefix temp-env binding is also peeled to reveal the global).
   - **Prefix temp-env `unset`:** Outside local cells, `v=temp cmd` where `cmd` runs `unset v` peels the `Restore` temp-env entry and reveals the pre-command global value of `v`.
4. **Array element subscripts `name[sub]`:**
   - `sub` is `@` or `*`: deletes the entire array `name` and scalar `env[name]`.
   - `name` is associative (`ShellArray::Assoc`): `'lit'` strips single quotes; `"..."` expands inner `$` / `` ` ``; unquoted containing `$` expands word parts; plain literal is used verbatim; deletes that key.
   - `name` is an explicit scalar (set in `env`, or under `-v` also declared-unset, and neither indexed nor associative array): fails with `not an array variable` (exit `1`).
   - `name` is an indexed array and `sub` is single- or double-quoted (`'k'` or `"k"`): fails with `not a valid identifier` (exit `1`); if `name` does not exist at all, quoted `sub` is a silent no-op (exit `0`).
   - Otherwise `sub` is evaluated as arithmetic (`f64_trunc` -> `i64`, parse failure fallback base-10 prefix or `0`). `idx >= 0` removes key `idx as u64`. `idx < 0` indexes `elements.len() as i64 + idx` into the sorted sparse elements of `name`; if `elements` is empty or `pos < 0`, fails with `bash: line <L>: unset: [<idx>]: bad array subscript\n` (exit `1`).

#### 5.5.2 Option table (`unset`)

| Option | Behaviour in `just-bash 3.6.0` (plus §9.1 / §9.2) | Basis | Case(s) |
|---|---|---|---|
| *(no flags)* | Variable-first mode (§9.1 owner decision): unsets variable/array/cell `<name>` if present, otherwise unsets function `<name>`. Zero args: no-op, exit `0`. | `ref-test` + §9.1 `upstream-defect` | `12`, `13`, `14`, `40` |
| `-v` | Variable-only mode for all subsequent operands (never touches `Vm.functions`). | `ref-test` | `12`, `14`, `40` |
| `-f` | Function-only mode for all subsequent operands: removes `Vm.functions[arg]`; never errors on missing functions or non-identifier names. | `ref-test` | `12` |
| `-n` | In `3.6.0`: not recognised (treated as invalid identifier `-n`, exit `1`, then dereferences following nameref). Subject to owner question `Q-L6a-1` (§9.2, recommended `upstream-defect`: unset nameref itself). Observed in reference, to confirm by snapshot. | `ref-code` | `15` / `42` |

#### 5.5.3 Error table (`unset`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case(s) |
|---|---|---:|---|---|---|
| Invalid identifier in default or `-v` mode (`unset 1bad`, `unset a-b`, `unset -z`) | ``bash: unset: `<arg>': not a valid identifier\n`` | `1` | Recoverable (continues operands) | `ref-code` (observed in reference, to confirm by snapshot) | `15` |
| Readonly variable or readonly array (`unset R`, `unset 'RO_ARR[0]'`, or nameref pointing to readonly `R`) | `bash: unset: <target>: cannot unset: readonly variable\n` | `1` | **Recoverable** (continues operands; unlike assignment, `unset` on readonly is non-fatal!) | `ref-code` (observed in reference, to confirm by snapshot) | `15` |
| Subscript on scalar variable (`s=1; unset 's[0]'`) | `bash: unset: <name>: not an array variable\n` | `1` | Recoverable (continues operands) | `ref-code` (observed in reference, to confirm by snapshot) | `14`, `15` |
| Quoted string subscript on indexed array (`a=(1); unset "a['k']"`) | `bash: unset: <quoted_sub>: not a valid identifier\n` | `1` | Recoverable (continues operands) | `ref-code` (observed in reference, to confirm by snapshot) | `15` |
| Out-of-bounds negative subscript on empty or indexed array (`a=(1); unset 'a[-2]'`) | `bash: line <N>: unset: [<evaluated_idx>]: bad array subscript\n` | `1` | Recoverable (continues operands) | `ref-code` (observed in reference, to confirm by snapshot) | `15` |

---

### 5.6 `eval` (Slice `L6a-2`)

L5-5 (`spec/lots/L5.md` §4.3, §5.9.1, §5.9.3) owns `ProgEnd(Eval)`, `maxSourceDepth` recursion enforcement (`exit 126`), control-flow pass-through (`break`, `continue`, `return`, `exit`), and error containment. L6a owns the complete option/error surface, shared fd-0 read-offset semantics with `read`, and the pre-allocation byte-length checks of §4.2 item 3.

#### 5.6.1 Option table (`eval`)

| Option / Form | Behaviour in `just-bash 3.6.0` | Basis | Case(s) |
|---|---|---|---|
| *(no args)* or whitespace-only joined args (`eval`, `eval ""`, `eval "  \t "`) | No-op; preserves stdin offset; exit `0`. | `ref-test` | `17` |
| `--` *(as first arg)* | Consumes `--` and joins `args[1..]` with `" "` for evaluation (`eval -- -x` runs command `-x`). Observed in reference, to confirm by snapshot. | `ref-code` | `17` |
| `-` *(single dash as first arg)* | Treated as an ordinary command operand, NOT an option terminator (`eval -` attempts to run command `-` -> `127`). Observed in reference, to confirm by snapshot. | `ref-code` | `17` |
| Unredirected vs redirected stdin | Unredirected `eval 'read a'` shares the enclosing scope's fd `0` so a subsequent `read b` reads the next line; `printf ... \| eval 'read a'` or `eval 'read a' < f` scopes fd `0` to `eval` and restores the outer fd `0` afterward. Observed in reference, to confirm by snapshot. | `ref-code` | `32` (`L6a-3`) |

#### 5.6.2 Error table (`eval`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case(s) |
|---|---|---:|---|---|---|
| Leading invalid option (`eval -x`, `eval -z`, `args[0]` matching `^-.+` and `!= "--"`) | `bash: eval: <opt>: invalid option\neval: usage: eval [arg ...]\n` | `2` | Recoverable | `ref-code` (observed in reference, to confirm by snapshot) | `17` |
| Parser syntax error in evaluated text (`eval 'for do done'`) | `bash: eval: Parse error at <L>:<C>: <msg>\n` | `1` | Recoverable (script continues) | `ref-test` | `18` |
| Lexer error in evaluated text (`eval "echo 'unterminated"`) | `bash: line <N>: <msg>\n` | `2` (`unverified`: pinned by snapshot) | **Fatal** (not caught by `eval`'s parser-error recovery path in `3.6.0`) | `ref-code` (observed in reference, to confirm by snapshot) | `18` (and L5 `56`) |
| `eval` nesting depth `>= maxSourceDepth` (L5 §5.9.3 `sandbox` row) | `bash: eval: maximum nesting depth (<cap>) exceeded, increase executionLimits.maxSourceDepth\n` | `126` | `LimitExceeded` (`maxSourceDepth`) | `ref-code` (`sandbox`, L5 `73`) | `46`, L5 `73` |
| Joined `eval` text exceeds `maxStringLength` or `maxSourceBytes` (§4.2 item 3, §9.3) | `bash: eval: string length limit exceeded (<cap> bytes)\n` / `bash: script input size limit exceeded (<cap> bytes)\n` | `126` | `LimitExceeded` (`maxStringLength` / `maxSourceBytes`, before join allocation) | `ref-code` (`sandbox`, §9.3) | `46` |

---

### 5.7 `source` and `.` (Slice `L6a-2`)

L5-5 (`spec/lots/L5.md` §4.3, §5.9.2) owns `ProgEnd(Source)`, `$PATH` + `cwd` file lookup, `return` unwinding out of sourced files, `BASH_SOURCE` function-definition tagging, and `maxSourceDepth`. L6a owns the complete option/error surface (`--`, non-option `-x` filename behaviour, directory targets, caller-positional inheritance when no extra args are passed) and pre-allocation file-size limits (§4.2 item 3). Note: `.` is a POSIX special builtin (`set -o posix` persists prefix assignments on `.` per L5 §5.13 item 4), while `source` is not.

#### 5.7.1 Option table (`source` / `.`)

| Option / Form | Behaviour in `just-bash 3.6.0` | Basis | Case(s) |
|---|---|---|---|
| `--` *(as first arg)* | Ends option scanning (`source -- -file.sh` sources `-file.sh`; `source --` with no second arg fails with `filename argument required`, exit `2`). Observed in reference, to confirm by snapshot. | `ref-code` | `19`, `20` |
| Leading `-<opt>` other than `--` (e.g. `source -x`) | Not treated as an option: `-x` is used literally as the `<filename>` operand and searched in `$PATH` then `cwd`. Observed in reference, to confirm by snapshot. | `ref-code` | `20` |
| `<file>` *(no extra args)* | Runs `<file>` in the current shell environment; caller's `$1..$N`, `$#`, `$@` remain visible (and mutable by `set --` / `shift` inside `<file>`). | `ref-test` / `ref-code` (observed in reference, to confirm by snapshot) | `19` |
| `<file> <arg1...>` | Temporarily replaces positional parameters for `<file>` and restores caller positionals on exit (`$1..$9` restore quirk of L5 §5.9.2 / L5 Case `59`). | `ref-test` | `19`, L5 `58`–`59` |

#### 5.7.2 Error table (`source` / `.`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case(s) |
|---|---|---:|---|---|---|
| Missing filename (`source`, `.`, `source --`, `. --`) | `bash: source: filename argument required\n` *(always `source:`, even when invoked as `.`)* | `2` | Recoverable | `ref-test` | `20` |
| File not found (or target with `/` or `cwd` fallback is a directory) | `bash: <filename>: No such file or directory\n` | `1` | Recoverable | `ref-test` / `ref-code` (directory case observed in reference, to confirm by snapshot) | `20` |
| Parse error in sourced file | `bash: <filename>: Parse error at <L>:<C>: <msg>\n` | `1` | Recoverable | `ref-code` (observed in reference, to confirm by snapshot) | `20` |
| `source_depth >= maxSourceDepth` | `bash: source: maximum nesting depth (<cap>) exceeded, increase executionLimits.maxSourceDepth\n` | `126` | `LimitExceeded` (`maxSourceDepth`, checked before read) | `ref-code` (observed in reference, to confirm by snapshot) | `46`, L5 `60` |
| Sourced file byte size exceeds `maxStringLength` / `maxSourceBytes` / `maxLiveBytes` (§4.2 item 3, §9.3) | `bash: source: string length limit exceeded (<cap> bytes)\n` / `bash: script input size limit exceeded (<cap> bytes)\n` | `126` | `LimitExceeded` (checked before `live` copy) | `ref-code` (`sandbox`, §9.3) | `46` |

---

### 5.8 `exec` and VFS user-script execution (Slice `L6a-2`)

L5-3 (`spec/lots/L5.md` §5.10.5) owns persistent redirections when `exec` has no command operand (`exec 3>f`, `exec >out`, `exec --` with zero post-`--` arguments; prefix assignments undone, exit `0`). L6a owns `exec` with a command operand and VFS user-script execution (`Dispatch::Script`, §4.3 item 3).

#### 5.8.1 Script-replacement semantics (owner decision, §9.1 `upstream-defect`, Case `39`)
- In `just-bash 3.6.0`, `exec cmd args...` was a stub that ran `cmd` and continued executing subsequent statements in the script (and `exec -- cmd` silently dropped `cmd`).
- **Decided behaviour (§9.1):** `exec [--] cmd [args...]` applies its redirections persistently to the fiber's `FdTable`, keeps prefix assignments (`FOO=1 exec cmd`) exported to `cmd`, dispatches `cmd` inside the kernel with `skip_functions = true` (emitting `bash:builtin:<cmd>` when `<cmd>` is in the 59 builtin names per L5 §5.13, never calling shell functions, and **never spawning a host process**, §4.3 item 1), and then **unwinds the current execution scope via `unwind_exit(skip_exit_trap = true)`** with `cmd`'s exit status (including `127` / `126` when `cmd` is missing or non-executable):
  - At top-level script scope (including inside a function, `eval`, or `source` called from top level): ends the script immediately; subsequent statements do **not** run, and the script's `EXIT` trap does **not** run.
  - Inside `( ... )`, `$(...)`, `<(...)`/`>(...)`, a multi-stage pipeline stage, or a child VFS script (`SubshellEnd` / `StageEnd` / `SubstEnd`): terminates **only** that subshell/stage/substitution/child-script without running that subshell's `EXIT` trap, returning `cmd`'s exit status to the parent shell, which continues normally.

#### 5.8.2 Option table (`exec`)

| Option / Form | Behaviour in `just-bash 3.6.0` (plus §9.1 / §9.2) | Basis | Case(s) |
|---|---|---|---|
| *(redirections only, or `exec --` with 0 operands)* | Applies redirections persistently to `FdTable`, restores prefix assignments, returns `0` (`L5` §5.10.5). | `ref-code` (L5 `40`) | `21`, L5 `40` |
| `exec cmd [arg...]` | Runs `cmd [arg...]` in-kernel with persistent redirections; under §9.1 owner decision (`upstream-defect`), ends the current script/subshell with `cmd`'s exit code without firing `EXIT` (`3.6.0` stub continued the script). | `ref-code` + §9.1 `upstream-defect` | `21` (parity snapshot), `39` (decided) |
| `--` *(followed by `cmd [arg...]`)* | Under §9.1 owner decision (`upstream-defect`), ends option parsing and executes `cmd [arg...]` (`3.6.0` swallowed `cmd` and returned `0`). | `ref-code` + §9.1 `upstream-defect` | `39` |
| `-c`, `-l`, `-a <name>` | Not implemented in `3.6.0` (`-c` / `-l` / `-a` treated as command name -> `127`). Subject to owner question `Q-L6a-3` (§9.2; recommendation: keep `--` only). Observed in reference, to confirm by snapshot. | `ref-code` | `21` / `44` |

#### 5.8.3 Error table (`exec` & `Dispatch::Script` VFS user scripts)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case(s) |
|---|---|---:|---|---|---|
| Redirection failure on `exec` (`exec </nosuch`) | `bash: <target>: No such file or directory\n` (or §5.10.9 L5 diagnostic) | `1` | Recoverable in `3.6.0` (`L5` §5.10.7; fatal in `set -o posix`) | `ref-code` (L5 `39`–`41`) | `21` |
| `exec <unknown>` (command not in builtins / `$PATH`) | `<unknown>: command not found\n` *(note: `3.6.0` omits the `bash: ` prefix when `exec` dispatches a missing command — or `bash: <unknown>: command not found\n`; Room 2 matches the recorded snapshot)* | `127` | Ends current script/subshell under §9.1 (no `EXIT` trap) | `ref-code` (observed in reference, to confirm by snapshot) | `21`, `39` |
| Explicit path (`./s.sh` or `exec ./s.sh`) does not exist | `bash: <path>: No such file or directory\n` | `127` | Recoverable for normal call; ends scope under `exec` (§9.1) | `ref-code` (observed in reference, to confirm by snapshot) | `27`, `39` |
| Explicit path is a directory or lacks execute mode (`mode & 0o111 == 0`) | `bash: <path>: Permission denied\n` | `126` | Recoverable for normal call (`status: Completed`, NOT `LimitExceeded`); ends scope under `exec` (§9.1) | `ref-code` (observed in reference, to confirm by snapshot) | `27` |
| Child VFS script has a parser syntax error | `bash: <resolved_path>: Parse error at <L>:<C>: <msg>\n` | `1` | Ends child script only; caller continues with `$? = 1` | `ref-code` (observed in reference, to confirm by snapshot) | `28` |
| Child VFS script recursion reaches `maxSourceDepth` (§4.3 item 3, §9.3) | `bash: <resolved_path>: maximum nesting depth (<cap>) exceeded, increase executionLimits.maxSourceDepth\n` | `126` | `LimitExceeded` (`maxSourceDepth`, checked before read) | `ref-code` (`sandbox`, §9.3) | `47` |
| Child VFS script size exceeds `maxStringLength` / `maxSourceBytes` (§4.2 item 3, §9.3) | `bash: <ctx>: string length limit exceeded (<cap> bytes)\n` / `bash: script input size limit exceeded (<cap> bytes)\n` | `126` | `LimitExceeded` (checked before `live` copy) | `ref-code` (`sandbox`, §9.3) | `47` |

---

### 5.9 `command` (Slice `L6a-2`)

`command` bypasses shell functions (`skip_functions = true`) while keeping all pre-function and post-function builtins, registered kernel/custom commands, and executable VFS scripts reachable (`L5` §5.13). Leading arguments starting with `-` are scanned until `--` or the first non-`-` word; `-` alone is a no-op option word; bundled flags (`-pv`, `-vV`) are supported.

#### 5.9.1 Option table (`command`)

| Option | Behaviour in `just-bash 3.6.0` (plus §9.2 `Q-L6a-2`) | Basis | Case(s) |
|---|---|---|---|
| *(no args)*, `command --`, or `command -p` / `-v` / `-V` with 0 command operands | No-op; exit `0`, empty stdout/stderr. Observed in reference, to confirm by snapshot. | `ref-code` | `22` |
| `command [--] <cmd> [arg...]` | Dispatches `<cmd> [arg...]` with `skip_functions = true` (emitting `bash:builtin:<cmd>` if `<cmd>` is in the 59 builtin names). Observed in reference, to confirm by snapshot. | `ref-code` | `22`, L5 `77` |
| `-p` | Overrides `$PATH` with `/usr/bin:/bin` and bypasses `Shell.paths` hash lookup/insertion when executing `<cmd>`. (Under `Q-L6a-2`, `-p` also applies to `-v`/`-V` PATH resolution.) Observed in reference, to confirm by snapshot. | `ref-code` | `22`, `24` / `43` |
| `-v <name...>` | Prints one concise line per found `<name>` without executing (checked in exact `3.6.0` order: alias `alias <n>='<v>'\n` -> 21 shell keywords `<n>\n` -> 59 shell builtins `<n>\n` *(before functions!)* -> defined functions `<n>\n` -> slashed VFS executable `<n>\n` -> registered command `/usr/bin/<n>\n` or `$PATH` match; plus unslashed `$PATH` executable VFS scripts if `Q-L6a-2` §9.2 is approved). Empty `""` or missing `<name>` prints nothing on stdout/stderr and sets sticky exit `1`. Observed in reference, to confirm by snapshot. | `ref-code` | `23`, `24`, `43`, L5 `77` |
| `-V <name...>` | Verbose description (wins if combined as `-vV` / `-Vv`): alias `<n> is an alias for "<v>"\n`; keyword `<n> is a shell keyword\n`; builtin `<n> is a shell builtin\n`; function `<n> is a function\n` (no body); slashed VFS executable `<n> is <n>\n`; registered/PATH file `<n> is <path>\n`. Missing `<name>` prints `<n>: not found\n` to stderr (no `bash: ` prefix!) and sets sticky exit `1`. Observed in reference, to confirm by snapshot. | `ref-code` | `23`, `24`, `43` |
| Unknown flag character in `-<chars>` (e.g. `command -z echo hi`) | Silently ignored in `3.6.0`; remaining options/command still run. Observed in reference, to confirm by snapshot. | `ref-code` | `22` |

#### 5.9.2 Error table (`command`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case(s) |
|---|---|---:|---|---|---|
| `command -v <missing>` or `command -v ""` | *(empty)* | `1` | Recoverable (continues remaining `<name...>` operands) | `ref-code` (observed in reference, to confirm by snapshot) | `24` |
| `command -V <missing>` (including non-executable or directory `/path`) | `<missing>: not found\n` *(no `bash: ` prefix)* | `1` | Recoverable (continues remaining `<name...>` operands; `command -V ""` sets exit `1` with empty stderr) | `ref-code` (observed in reference, to confirm by snapshot) | `24` |
| `command <missing>` (execution mode) | `bash: <missing>: command not found\n` (or `No such file or directory` / `Permission denied` `126` if slashed) | `127` / `126` | Recoverable | `ref-code` (observed in reference, to confirm by snapshot) | `22` |

---

### 5.10 `builtin` (Slice `L6a-2`)

#### 5.10.1 Option table (`builtin`)

| Option / Form | Behaviour in `just-bash 3.6.0` | Basis | Case(s) |
|---|---|---|---|
| *(no args)* or `builtin --` *(no post-`--` args)* | No-op; exit `0`, empty stdout/stderr. Observed in reference, to confirm by snapshot. | `ref-code` | `25` |
| `--` *(as first arg)* | Strips `--` and dispatches `args[1]` as the builtin name with `args[2..]`. Observed in reference, to confirm by snapshot. | `ref-code` | `25` |
| `builtin [--] <name> [arg...]` | Verifies `<name>` is in the static 59-entry `bash:builtin:*` set (§4.3 item 2); if so, dispatches `<name>` with `skip_functions = true` (emitting `bash:builtin:<name>`). Note: `echo`, `printf`, `pwd`, `test`, `[`, `true`, `false` are in the 59 set and succeed even when shadowed by functions; `cat`, `ls`, `grep`, and VFS scripts are NOT in the 59 set and fail with exit `1`. Observed in reference, to confirm by snapshot. | `ref-code` | `25`, `26`, L5 `77` |

#### 5.10.2 Error table (`builtin`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case(s) |
|---|---|---:|---|---|---|
| `<name>` is not in the 59 shell builtins (`builtin ls`, `builtin myfunc`, `./script.sh`), OR leading `-<opt>` other than `--` (`builtin -n`) | `bash: builtin: <name>: not a shell builtin\n` | `1` | Recoverable | `ref-code` (observed in reference, to confirm by snapshot) | `26` |
| `<name>` is one of the 12 unimplemented names in the 59-builtin set (e.g. `builtin caller`, `builtin ulimit`) | Emits `bash:builtin:<name>`, falls through to external lookup, and prints `bash: <name>: command not found\n` (`L5` §5.8.4) | `127` | Recoverable | `ref-code` (observed in reference, to confirm by snapshot) | `26` |

---

### 5.11 `read` (Slice `L6a-3`)

`read` consumes from stdin (pipe, `<`, `<<<`, `<<`, or enclosing compound/eval shared stdin) or from an explicit descriptor (`-u <fd>`), advancing the source `FdEntry`'s shared byte offset by the **exact** number of bytes consumed so subsequent `read` / `cat` calls continue seamlessly (`L5` §4.4, Case `37`). Smooshed option clusters (`-rn3`, `-rd ''`, `-u3`, `-pPrompt`) are scanned left-to-right; options taking an argument (`-d`, `-n`, `-N`, `-a`, `-p`, `-u`, `-t`) consume the remainder of the current word if non-empty, else the next argument word (if missing at end of `args`, the option is a silent no-op).

#### 5.11.1 Backslash, delimiter & `IFS` splitting rules
1. **Validation before read:** Collect all destination names: the target array name if `-a` is active, and the destination variable operands (defaulting to `["REPLY"]` when neither variable operands nor `-a` are given, plus `"REPLY"` whenever `-N` is set with no variable operands). Validate each as a legal shell identifier (recoverable exit `1` on failure) and check `VarAttrs::READONLY` (**fatal** exit `1` on failure) **before** reading or advancing any fd (`ref-test`).
2. **Line/record read modes:**
   - **`-N <nchars>` (`nchars >= 0`):** Read `min(nchars, remaining)` UTF-8 characters/bytes verbatim (ignoring `-d` delimiters and `\` escapes), checking `maxStringLength` before copying (§4.2 item 1), advance fd, assign the whole chunk to the first destination variable (or `"REPLY"` if no variable operand was given, leaving any `-a` array untouched), set any remaining destination variables to `""`, and exit `0` iff `read_count >= nchars`, else `1`.
   - **`-n <nchars>` (`nchars >= 0`):** Read until `<delim>`, EOF, or `char_count == nchars`. In non-`raw` mode, `\<newline>` (when `<delim>` is `\n`) consumes both bytes and counts as `0` chars; any other `\X` consumes both bytes, appends `X`, and counts as `1` char. Exit status at end is `0` iff `char_count >= nchars || hit_delim`, else `1`; then proceed to step 3 (`REPLY` or `IFS` split).
   - **Default delimiter scan:** Active delimiter is `\0` when `-d ""`, else `<delim>` (default `\n`; note `3.6.0` compares single characters against the active delimiter, so multi-character `-d ab` never matches and reads to EOF). In non-`raw` mode, `\<newline>` is always skipped as line continuation (even under non-`\n` `-d`), `\<delim>` appends literal `<delim>`, and other `\X` remain `\X` until field splitting unescapes `\(.) -> $1`. If EOF is reached with `0` bytes remaining on the input stream and `line` empty, clear all destination variables to `""` (and clear any `-a` array) and exit `1`; if EOF is reached after reading `>= 1` bytes without hitting `<delim>`, populate variables normally and exit `1`.
3. **Assignment & `IFS` field splitting (`REPLY` vs `-a` vs `v1 ... vk`):**
   - **Implicit `REPLY` (no variable operands and `-a` unset):** Do **not** split on `IFS` (leading and trailing whitespace preserved); unescape `\(.) -> $1` if `!raw`; store in `REPLY`.
   - **`-a <arr>`:** Split `line` with `IFS` (`IFS=""` -> `[]` if `line == ""`, `[line]` otherwise, `ref-test`; non-empty `IFS` collapses leading/inter-word `IFS` whitespace `' '`/`'\t'`/`'\n'`, emits empty fields for leading or consecutive non-whitespace `IFS` delimiters, ignores a single trailing non-whitespace delimiter, and treats `\X` as non-delimiter when `!raw`), checking `maxArrayElements` per word (§4.2 item 1); clear `<arr>` and assign unescaped words to `0..words.len()`.
   - **Explicit `v1 ... vk`:** Split into at most `k` fields. Assign unescaped fields `0 .. k-2` (or `""` when fewer fields exist) to `v_0 .. v_{k-2}`. For `v_{k-1}`: if fewer than `k` fields were started, assign `""`; else slice `line` from the `k`-th field's start offset to the end of `line`, strip trailing **unescaped** `IFS` whitespace (counting preceding `\` parity when `!raw`), then strip a single trailing **unescaped** non-whitespace `IFS` delimiter **iff** no other non-whitespace `IFS` char occurs earlier in that remaining slice, then unescape `\(.) -> $1` if `!raw`.

#### 5.11.2 Option table (`read`)

| Option | Behaviour in `just-bash 3.6.0` | Basis | Case(s) |
|---|---|---|---|
| *(no options, no vars)* | Reads one `\n`-delimited line from stdin into `REPLY` without `IFS` splitting, processing `\` escapes. | `ref-test` | `29` |
| `-r` | Raw mode: disables `\<newline>` continuation, `\` protection of `<delim>` and `IFS`, and `\` stripping. | `ref-test` | `29`, `30` |
| `-d <delim>` | Terminates record at `<delim>` (`-d ''` terminates at NUL `\0`). | `ref-test` | `30` |
| `-n <nchars>` | Reads at most `<nchars>` characters (or up to `<delim>`/EOF), then applies normal `REPLY` / `IFS` assignment (`-n 0` succeeds with `0` immediately). Observed in reference, to confirm by snapshot. | `ref-code` | `31` |
| `-N <nchars>` | Reads exact `<nchars>` characters ignoring delimiters and `IFS`, assigning the first destination variable (or `REPLY` if none) and `""` to any remaining destination variables. (`-a` + `-N` readonly check `ref-test`; exact read `ref-code`, observed in reference, to confirm by snapshot.) | `ref-test` / `ref-code` | `31`, `34` |
| `-a <array>` | Splits record on `IFS` into indexed array `<array>` at `0..N-1` (clears prior elements). | `ref-test` | `29`, `30`, `32` |
| `-u <fd>` | Reads from descriptor `<fd>` in `FdTable` (`-u 0` or `<fd>` duped from `0` reads stdin), advancing `<fd>`'s shared offset (`L5` §4.4). Observed in reference, to confirm by snapshot. | `ref-code` | `32`, `34` |
| `-t <sec>` | Timeout (`f64` parse; non-numeric `NaN` coerced to `0`): `-t 0` clears target array / sets target vars to `""` without consuming input and returns `0`; `-t > 0` reads available buffered input normally without host clock/sleep (`S11`). (Note `3.6.0` sentinel quirk: `-t < 0` other than `-1`, e.g. `-t -2`, returns `1` with empty stderr while `-t -1` acts as unset.) Observed in reference, to confirm by snapshot. | `ref-code` | `33`, `34` |
| `-p <prompt>` | Consumes prompt argument; ignored in non-interactive mode (no output). | `ref-test` | `33` |
| `-s`, `-e`, `-P`, `-i <init>` | Accepted and ignored in non-interactive mode (`-i` consumes next arg when standalone). Observed in reference, to confirm by snapshot. | `ref-code` | `33` |
| `--` | Ends option scanning; remaining arguments are destination variable names. Observed in reference, to confirm by snapshot. | `ref-code` | `33` |
| Unknown flag char in `-<chars>` (e.g. `read -z x`) | Silently skipped in `3.6.0`; read proceeds normally. Observed in reference, to confirm by snapshot. | `ref-code` | `33` |

#### 5.11.3 Error table (`read`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case(s) |
|---|---|---:|---|---|---|
| EOF (`0` bytes available, or delimiter not reached before EOF) | *(empty)* | `1` | Recoverable (variables cleared on 0-byte EOF, populated on partial-line EOF) | `ref-test` / `ref-code` | `29`, `30` |
| Invalid destination identifier (`read 1bad`, `read 'a[0]'`, `read -a 1bad`) | ``bash: read: `<name>': not a valid identifier\n`` | `1` | Recoverable (no input consumed) | `ref-code` (observed in reference, to confirm by snapshot) | `34` |
| Readonly destination variable/array (`readonly R=1; read R`, `read -a R`, `read -a a -N 1 R`) | `bash: <name>: readonly variable\n` | `1` | **Fatal** (aborts current script/subshell/pipeline-stage; no input consumed) | `ref-test` | `34` |
| Invalid `-n <arg>` or `-N <arg>` (non-numeric or `< 0`, e.g. `read -n -1`, `read -n abc`, `read -N -2`) | *(empty)* | `1` | Recoverable | `ref-code` (observed in reference, to confirm by snapshot) | `34` |
| Invalid `-u <arg>` (non-numeric or `< 0`, e.g. `read -u -1`, `read -u abc`) | *(empty)* | `1` | Recoverable | `ref-code` (observed in reference, to confirm by snapshot) | `34` |
| `-u <fd>` where `<fd>` is `1`, `2`, or an open write-only user fd (`exec 3>f; read -u 3`) | `bash: read: read error: <fd>: Bad file descriptor\n` | `1` | Recoverable | `ref-code` (observed in reference, to confirm by snapshot) | `34` |
| `-u <fd>` where `<fd> >= 3` is unopened or closed (`read -u 9`) | `bash: read: <fd>: invalid file descriptor: Bad file descriptor\n` | `1` | Recoverable | `ref-code` (observed in reference, to confirm by snapshot) | `34` |
| Negative timeout `-t <neg>` (`< 0` and `!= -1` in `3.6.0`, e.g. `read -t -2`) | *(empty)* | `1` | Recoverable | `ref-code` (observed in reference, to confirm by snapshot) | `34` |
| Record bytes exceed `maxStringLength` (§4.2 item 1) | `bash: read: string length limit exceeded (<cap> bytes)\n` | `126` | `LimitExceeded` (`maxStringLength`, before mutation) | `ref-code` (observed in reference, to confirm by snapshot) | `48` |
| Split fields exceed `maxArrayElements` (§4.2 item 1) | `bash: array element limit exceeded (<cap>)\n` | `126` | `LimitExceeded` (`maxArrayElements`, before mutation) | `ref-code` (observed in reference, to confirm by snapshot) | `48` |

---

### 5.12 `mapfile` and `readarray` (Slice `L6a-3`)

`mapfile` and `readarray` are aliases sharing identical behaviour and diagnostics (error messages always begin with `mapfile:` — without a `bash: ` prefix on identifier/origin errors, matching `3.6.0`, and with `bash: mapfile:` on `LimitExceeded` errors). Default target array is `MAPFILE`. Each record is truncated at its first `\0` NUL byte (when `<delim> != "\0"`); trailing `<delim>` is kept on each line unless `-t` is set (or `<delim> == "\0"`). When `origin == 0` (default or `-O 0`), the target array is cleared before inserting `0..lines.len()`; when `origin > 0`, existing elements outside `origin .. origin + lines.len()` are preserved (`ShellArray::Indexed` sparse storage, §4.2 item 2).

#### 5.12.1 Option table (`mapfile` / `readarray`)

| Option | Behaviour in `just-bash 3.6.0` (plus §9.1 `mapfile -u`) | Basis | Case(s) |
|---|---|---|---|
| *(no options, optional `<array>`)* | Clears `<array>` (default `MAPFILE`) and reads all `\n`-delimited lines from stdin (retaining trailing `\n` on delimited lines, truncating each line at `\0`); exit `0`. Observed in reference, to confirm by snapshot. | `ref-code` | `35` |
| `-t` | Strips the trailing `<delim>` from every read line. Observed in reference, to confirm by snapshot. | `ref-code` | `35`, `36` |
| `-d <delim>` | Uses `<delim>` as record delimiter (`-d ''` uses `\0`, never appending `\0` to stored elements; empty fallback `\n`). Observed in reference, to confirm by snapshot. | `ref-code` | `36` |
| `-n <count>` | Reads at most `<count>` lines after skipping (`0` or non-numeric = unlimited); advances the input stream only through the `<count>`-th delimiter when reading from an fd (`-u`) or shared stdin! Observed in reference, to confirm by snapshot. | `ref-code` | `36`, `41` |
| `-O <origin>` | Starts storing lines at sparse `u64` index `<origin>` (`0 ..= MAX_SAFE_INT`, e.g. `-O 4000000000` allocates only `lines.len()` sparse entries, §4.2 item 2); preserves existing elements when `<origin> > 0`. Observed in reference, to confirm by snapshot. | `ref-code` | `36`, `37` |
| `-s <count>` | Discards the first `<count>` records before retaining lines (charging `1` work unit per skipped record). Observed in reference, to confirm by snapshot. | `ref-code` | `36` |
| `-u <fd>` | **Owner decision (§9.1 `upstream-defect`, Case `41`):** reads from descriptor `<fd>` in `FdTable` (`-u 0` reads stdin), advancing `<fd>`'s shared offset by the bytes consumed (`3.6.0` skipped `-u <fd>` and read stdin). | `ref-code` + §9.1 `upstream-defect` | `41` |
| `-C <cb>`, `-c <q>` | Accepted along with their following option-argument word and ignored (owner decision §9.1: implement `-u` only). Observed in reference, to confirm by snapshot. | `ref-code` | `37` |
| `--` or unknown `-<opt>` | Skipped, and the next non-`-` word sets `<array>`. Observed in reference, to confirm by snapshot. | `ref-code` | `37` |

#### 5.12.2 Error table (`mapfile` / `readarray`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case(s) |
|---|---|---:|---|---|---|
| Invalid array identifier (`mapfile 1bad`, `readarray 'a[0]'`) | `mapfile: <name>: not a valid identifier\n` *(no `bash: ` prefix)* | `1` | Recoverable | `ref-code` (observed in reference, to confirm by snapshot) | `38` |
| Negative or `> MAX_SAFE_INT` origin (`mapfile -O -1`, `mapfile -O 99999999999999999`) | `mapfile: invalid array origin\n` *(no `bash: ` prefix)* | `1` | Recoverable (checked before reading/mutating) | `ref-code` (observed in reference, to confirm by snapshot) | `38` |
| Readonly target array (`readonly -a A=(1); mapfile A`, `readonly MAPFILE=1; mapfile`) | `mapfile: <name>: readonly variable\n` *(script-fatal readonly error with `"mapfile"` prefix, no `bash: `)* | `1` | **Fatal** (checked before reading) | `ref-code` (observed in reference, to confirm by snapshot) | `38` |
| Invalid / closed / write-only `<fd>` under `-u <fd>` (§9.1 `upstream-defect`) | Invalid `<fd>` (`< 0` or non-decimal): `bash: mapfile: <arg>: invalid file descriptor specification\n`; write-only `<fd>` (`1`, `2`, `N>f`): `bash: mapfile: read error: <fd>: Bad file descriptor\n`; closed/unopened `<fd> >= 3`: `bash: mapfile: <fd>: invalid file descriptor: Bad file descriptor\n` | `1` | Recoverable | §9.1 `upstream-defect` (GNU bash / `read -u` aligned) | `41` |
| Single line exceeds `maxStringLength` (§4.2 item 1) | `bash: mapfile: string length limit exceeded (<cap> bytes)\n` | `126` | `LimitExceeded` (`maxStringLength`, before mutating `<array>`) | `ref-code` (observed in reference, to confirm by snapshot) | `48` |
| Retained lines or merged sparse keys (`-O`) exceed `maxArrayElements` (§4.2 item 1, §9.3 `sandbox`) | `bash: array element limit exceeded (<cap>)\n` | `126` | `LimitExceeded` (`maxArrayElements`, checked before mutating `<array>`; `3.6.0` returned exit `1`) | `ref-code` (diverges as `sandbox`, §9.3) | `48` |

---

