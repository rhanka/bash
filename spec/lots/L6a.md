# Lot L6a — State-coupled builtins

**Size.** 3 points, Strong (plan §8 L6a, line 344).
**Builder.** Sonnet 5.5; fallback Gemini 4 Argon.
**Review.** Carbon, full review of every slice PR, dispatched only on a green `make check`.
**Branch.** `feat/l6a-builtins-state`, worktree `tmp/l6a-builtins-state` (landed as four sequential PR slices `L6a-1`, `L6a-2`, `L6a-3`, `L6a-4`, each targeting `<= 1 300` changed lines with a `1 500`-line hard cap, every commit `<= 150` changed lines).
**Outcome.** All 12 state-coupled shell builtins (`declare`/`typeset`, `local`, `readonly`, `export`, `unset`, `eval`, `source`/`.`, `exec`, `command`, `builtin`, `read`, `mapfile`/`readarray` — 15 `bash:builtin:*` coverage names) and in-kernel execution of executable VFS/host-mount user scripts (`Dispatch::Script`) run inside the `no_std` Rust/Wasm kernel with `just-bash@3.6.0` parity (plus decided `upstream-defect` and `sandbox` divergences, §9), transactional pre-allocation limit checks (`S3`, `S4`), zero host-process spawning (`S1`, `S2`), **0 B** of host JavaScript, and `M1 <= 25.0 ms` within the cumulative post-L5 startup budget.

---

## 1. Lane rules

- **Clean-room Room 2.** Room 2 builders and test writers MUST NOT read, import, execute, or cite `just-bash`, `tmp/refs/just-bash`, or `tmp/bench-engines/just-bash` (EVOL D20, Annex F). All oracle snapshot recording (`test/cases/l6a/*.snap.json`) and all `just-bash@3.6.0` benchmark baselines (§7 Gate 5) are Room 1 artifacts produced before Room 2 branches. Every behavioural rule, option table, diagnostic string, exit code, trap interaction, fd contract, limit check, and coverage trigger needed by Room 2 is specified in this document, `spec/SPEC_EVOL_BASH_SANDBOX.md`, `spec/lots/L4.md`, `spec/lots/L5.md`, and the committed Room-1 snapshots under `test/cases/`. On strict-parity cases (`divergence: null`), if a committed snapshot and prose in this document ever disagree, the snapshot wins and Room 2 reports the discrepancy to the conductor.
- **Oracle snapshots and divergence registration are Room 1 / conductor prerequisites.** Before each slice branches, Room 1 records and commits that slice's `test/cases/l6a/*.case.json` + `*.snap.json` against `just-bash@3.6.0`, registers that slice's decided rows from §9 in `DIVERGENCES.md` using the next free `V` number at registration, and updates `test/parity/exclusions.json`. Room 2 never hand-crafts, edits, or regenerates `.snap.json` files.
- **`no_std` Wasm target, zero external crates.** `kernel/` compiles to `wasm32-wasip2` with zero Wasm imports (EVOL D2, `S1`) and natively for `cargo test --lib`. `Cargo.lock` lists only `sentropic-bash-kernel`. `dependencies` stays empty across every `package.json`.
- **Transactional budgeted pre-allocation everywhere (`S3`, `S4`).** All heap allocations go through `kernel::mem::{Budget, KBox, KBytes, KChunks, KMap, KRc, KString, KVec, TryClone}` against `&Fiber.live` or `&Fiber.scratch`. Every prospective string growth, array merge, table sort/clone, Unicode case transformation, and file/stream read charges work and memory **before** mutating persistent shell bindings or advancing shared `FdTable` offsets (§4.2). Any `Status::LimitExceeded` (`exit 126`) rolls back uncommitted mutations of the failing builtin on the same fiber and leaves the `Bash` instance clean and reusable.
- **Zero Rust stack recursion per shell execution or wrapper-redispatch level.** `eval`, `source`/`.`, `exec`, trap handlers, and executable VFS/host-mount user scripts (`Dispatch::Script`) run as explicit frames on `Vm.frames` in the flat `Fiber::run_vm` loop; nested `command`, `builtin`, and `exec` wrappers peel iteratively in `O(1)` Rust stack space (§4.3 item 4). L3's recursive-descent parser remains bounded at AST nesting depth `200` as hardened by L5 §5.12 (`200 * max_bytes_per_level < 0.5 * wasm_stack`), is invoked only from the flat `run_vm` loop, and returns a completed `Program` before any statement executes, so Rust stack depth is `O(1)` in `maxCallDepth`, `maxSourceDepth`, and wrapper count. A Wasm `unreachable` trap on any input is an automatic `S3` gate failure.
- **Kernel-only lot, frozen WIT, zero JS bytes.** `host/**`, `wit/**`, `tools/**`, `Makefile`, and `kernel/src/limits.rs` are read-only. L6a adds **0 B** to `B_cold`, `Z_cold`, `B_total`, `Z_total`, and `T`.
- **Owner decisions honoured:** EVOL D1 (`just-bash@3.6.0` is the behavioural authority), D4 (fibers and in-kernel nesting), D6/D7 (budgeted memory and limit profiles), D9 (default-deny capabilities), D23 (closed divergence list), existing rows `V1`–`V16` of `DIVERGENCES.md`, L5's 05/12 owner bindings (`EXIT`/`ERR` trap subset and GNU independent file offsets on `>f 2>f`), and the §9 decisions of this spec.
- **Language & hygiene.** Code, comments, commits, PRs, and specs are in English. Express uncertainty solely with factual status terms (`unknown`, `unverified`, `partial`). Never write to host `/tmp`, never add `.py` files, and never add AI attribution trailers.

---

## 2. Scope, out-of-scope, L5 boundary & slice plan

### 2.1 Scope, entry & exit
- **Scope (`plan/PLAN_BASH_SANDBOX_V1.md` §8 L6a, line 344):** the 12 state-coupled shell builtins (15 `bash:builtin:*` names): `declare`/`typeset`, `local`, `readonly`, `export`, `unset`, `eval`, `source`/`.`, `exec`, `command`, `builtin`, `read`, and `mapfile`/`readarray`, together with in-kernel execution of executable VFS/host-mount user scripts (`Dispatch::Script`).
- **Entry:**
  1. Lot L5 (`L5-1` through `L5-6`, including the `EXIT`/`ERR` trap subset and GNU independent file offsets on separate opens `>f 2>f`) merged on `main`;
  2. Post-L5 `main` cold-start baseline (`M1_entry`, `M6_entry`) measured via 5 Annex H pairs and confirmed `<= 24.65 ms` (§8.1);
  3. Decided §9 divergence and sandbox rows (`D-L6a-1`..`D-L6a-3`, `P-L6a-1`..`P-L6a-13`, `S-L6a-1`..`S-L6a-5`) registered in `DIVERGENCES.md` and `test/parity/exclusions.json`, and Room-1 `.case.json` + `.snap.json` + oracle perf baselines committed.
- **Exit:** Every strict-parity case in `test/cases/l6a/` passes `defineParityTests` (`failed === 0`, `notCovered === 0`); every decided divergence/sandbox case in Group D passes its direct assertion in `test/parity/l6a.test.mjs`; both `pending-l6a` cases from L5 (`l5/redir-loop-stdin-ownership` #37 and `l5/dispatch-command-builtin` #77) are unexcluded and passing (`pending-l6a === 0`); every option row and every error row in §5 is covered by its mapped step in §6.5 (or by the §7 Gate 4 assertion that §6.5 names, for the rows no case step can build); all eight gates of §7 (`make check`, parity/coverage, caps/rollback, security, perf, native unit, fuzz, and Gate 8 `M1 <= 25.0 ms`) are green. Any feature deferral requires an explicit owner decision, a `DIVERGENCES.md` entry, and an explicit amendment to this exit contract (§8.3).

### 2.2 Exact boundary with L4 (on `main`) and L5 (`spec/lots/L5.md`)

| Mechanism | Owned by | Consumed / extended by L6a |
|---|---|---|
| Sparse `ArrayStore` (`ShellArray::Indexed(KVec<(u64, KBytes)>)`, `Assoc(KVec<(KBytes, KBytes)>)`), `VarAttrs`, literal assignment-builtin word-expansion rule (`local`, `declare`, `typeset`, `export`, `readonly`), `$_` array-name rule | L4 (`kernel/src/fiber/array.rs`, `vars.rs`, `vm.rs`) | `L6a-1` replaces the minimal `DeclareFlags` / `exec_assign_builtin` / `apply_declare_item` scaffolding in `vm.rs` with `decl.rs`: full option parsing, `+` attribute clearing, `-p`/`-f`/`-F`/no-arg listings, linear sparse merge, conversion checks, nameref referent validation, and transactional `maxStringLength`/`maxArrayElements` pre-checks. |
| `FuncFrame`, `SavedCell` dynamic-scope shadow/restore, `local` outside-function check, nameref chain resolver (`NAMEREF_MAX_CHAIN = 100`), `FUNCNAME` / `BASH_LINENO` / `BASH_SOURCE` | L5-1 (`spec/lots/L5.md` §4.2, §5.1–§5.5) | `L6a-1` extends `SavedCell` (§4.1) for local export/declaration restoration and `declare -g` hidden-global updates under shadowing locals; `L6a-2` implements `unset` (`-v`, `-f`, `-n`, variable-first rule, same-frame value-unset vs cross-frame cell-unset vs prefix temp-env reveal). |
| Per-fiber `FdTable` (`std: [FdEntry; 3]`, `user: KVec<(u32, FdEntry)>`, `next_var_fd`), GNU independent file offsets on separate opens (`>f 2>f`, `3<f 4<f`) vs shared `pos: KRc<Cell<u64>>` on dups (`2>&1`, `4<&3`), persistent redirection-only `exec`, `maxFileDescriptors` | L5-3 + 05/12 owner decision (`spec/lots/L5.md` §4.4, §5.10) | `L6a-3` supersedes L5 §5.10.5 on `exec [--] cmd` (§2.2.1); `L6a-4` adds `FdEntry`-derived `read [-u fd]` and `mapfile [-u fd]` across `Stdin`, `Input`, `ReadWrite`, `Null`, `Closed`, write-only fds, and `<(cmd)` descriptors with commit-on-success offset updates. |
| `Traps` subset (`EXIT`, `ERR`, `trap -p/-l/-`), `errexit`, compound-body and `eval`/`source` error containment | L5-4, L5-5 (`spec/lots/L5.md` §4.5, §5.8.5–§5.8.6) | `L6a-3` integrates `EXIT`/`ERR` trap rules for `exec` replacement vs resolution failure (`execfail`), child-script trap isolation (`Frame::ScriptEnd`), `eval`/`source`, and fatal vs recoverable L6a builtin errors (§4.4). |
| `Vm.cur: Option<KRc<Program>>`, `ProgEnd` (`Eval`, `Source`, `Trap`), `maxSourceDepth`, L5-6 parser-depth hardening (`<= 200`), 59-entry `u8` builtin ID dispatch table, POSIX special-builtin prefix persistence | L5-1, L5-5, L5-6 (`spec/lots/L5.md` §4.3, §5.9, §5.12, §5.13) | `L6a-3` adds `ProgKind::Script` + `Frame::ScriptEnd`, streaming bounded `ScriptRead`/`SourceRead` on VFS/host mounts, iterative budgeted wrapper redispatch (`command`, `builtin`, `exec`), `ShoptOpts.execfail`, and flips the remaining L6a dispatch entries. |

#### 2.2.1 Formal supersession of L5 `exec` clauses (effective in `L6a-3`)
Per the 05/12 binding owner decision (`D-L6a-1`), `L6a-3` formally supersedes two transitional clauses of `spec/lots/L5.md`:
1. **Supersedes L5 §5.10.5 ("Persistent"):**
   - L5 wrote: *"`exec` with no arguments, or `exec` whose first expanded argument is `--` even if followed by more words ... `exec -- echo hi` ignores `echo hi`, prints nothing, and returns status 0 ... `exec cmd args` (L6a) runs `cmd` with persistent redirections and continues the script."*
   - **New contract (`L6a-3`):** Only `exec` with zero arguments (`args.is_empty()`) or `exec --` with zero post-`--` arguments (`args == [b"--"]`) takes the redirection-only path (applying redirections persistently, undoing prefix assignments, returning `0`). Whenever a command operand follows (`exec cmd ...` or `exec -- cmd ...`), `--` only terminates option scanning and `exec` executes the replacement/failure protocol of §5.8.1.
2. **Updates L5 §5.13 item 2 ("Simple-command order"):**
   - The pre-coverage persistent-redirection short-circuit runs **only** when the expanded command name is `exec` (unshadowed by a shell function outside POSIX mode; in POSIX mode `exec` is a special builtin so it precedes functions and cannot be defined as a function) **and** `args` is `[]` or `["--"]`. When `exec` has a command operand, its redirections still apply persistently (`EXEC_REDIRECTION_POLICY`), `bash:builtin:exec` fires, prefix assignments stay exported for `cmd` (unless `exec` fails resolution and continues under `shopt -s execfail`), and `exec` enters the iterative wrapper dispatcher (§4.3 item 4).
3. **Impact on L5 test cases:** L5 Cases `30`, `32`, `40`, `42`, and `74` invoke `exec` solely with redirections (`exec 3>/o`, `exec >/all`, `$runner >/r`, `exec 99999999999>/big`) and require **zero** `.case.json` or `.snap.json` changes. Any native unit test in `kernel/src/fiber/fdtab_tests.rs` asserting L5's transitional `exec -- echo hi` no-op is updated in `L6a-3` to assert replacement (`hi\n`, subsequent statements skipped).

### 2.3 Out of scope for L6a
- `test`/`[` full semantics, `getopts`, `let`, `shift`, `type`, `caller`, `pushd`/`popd`/`dirs`, `hash`, `help`, `wait`, `alias`/`unalias`, `history`, `compgen`/`complete`/`compopt`, and the **12 unimplemented builtins** in the 59-entry `bash:builtin:*` table (`caller`, `ulimit`, `umask`, `times`, `kill`, `jobs`, `fg`, `bg`, `disown`, `suspend`, `fc`, `enable`; note `trap` landed in L5-4 and `history` is a registered stub/L6b builtin) — **Lot L6b** (`command -v`/`-V` in `L6a-3` exposes reusable lookup helpers for `L6b` `type`).
- Standalone `printf -v` / `kernel/src/cmd/printf.rs` — **Lot L9b**.
- External `bash`/`sh -c`, `env`, `printenv`, `xargs`, `find -exec`, `timeout`, `time` commands — **Lot L9a-2**.
- Interactive readline editing (`read -e`, `-i`, TTY prompt emission for `-p`) — non-interactive sandbox parity only.
- Any modification to `host/**`, `wit/**`, `tools/**`, `Makefile`, or `kernel/src/limits.rs`.

### 2.4 Four-slice plan, file-by-file line budgets & core Wasm caps

Extracting ~185 lines from `vm.rs` counts both deletions and insertions, and L6a ships `>= 95` native Rust unit tests plus 6 JS gate suites alongside substantial scope, dispatch, and stream-I/O state machines (~4,300 total changed lines). L6a is therefore split into **four** sequential PR slices, each budgeted file-by-file below `1 300` changed lines (`insertions + deletions`, hard cap `1 500`; split before review if approached):

| Slice | Scope (builtin / coverage-name count) | File-by-file changed-line estimate (`+ins / -del`) | Changed-line total | Core Wasm est. / cap (raw / gzip) |
|---|---|---|---:|---:|
| **`L6a-1`** | **Scope extensions & declarations** (`4` builtins / `5` names: `declare`/`typeset`, `local`, `readonly`, `export`): `SavedCell` extensions, `declare -g` under shadowing local, linear sparse array merge, shared quoting, nameref referent & readonly validation, transactional multi-operand rollback. *(Exit: Cases `1`–`11`, `16`, `43`, `44`, `48`, `52`; `>= 25` unit tests.)* | `vm.rs` `+45/-185` (230); `scope.rs`+`array.rs`+`xform.rs` `+130/-20` (150); `decl.rs` `+460/-0` (460); `decl_tests.rs` `+210/-0` (210); `l6a.test.mjs`+`l6a-caps`+`l6a-coverage` `+160/-0` (160) | ~`1 210` (`<= 1 300`) | `+6.5 KB` est. (`<= +8 000 B` / `<= +3 000 B`) |
| **`L6a-2`** | **`unset` & scope-unwind invariants** (`1` builtin / `1` name: `unset`): `-v`, `-f`, `-n`, variable-first rule, same-frame value-unset vs cross-frame cell-unset vs temp-env reveal, `fully_unset` tombstone & temp-env peel (§4.1 item 5, §5.5.1, `P-L6a-13`), assoc & sparse indexed subscripts, declaration/unset security suite. *(Exit: Cases `12`–`15`, `40`, `42`, `47`, `57`; `>= 20` unit tests.)* | `scope.rs`+`vm.rs` `+95/-15` (110); `unset.rs` `+340/-0` (340); `unset_tests.rs` `+190/-0` (190); `l6a.test.mjs`+`l6a-caps`+`l6a-security` `+180/-0` (180) | ~`820` (`<= 1 300`) | `+3.5 KB` est. (`<= +4 500 B` / `<= +1 800 B`) |
| **`L6a-3`** | **Dispatch, `exec`, `eval`/`source` streaming caps & `Dispatch::Script`** (`5` builtins / `6` names: `exec`, `command`, `builtin`, `eval`, `source`/`.`, plus child scripts): iterative budgeted wrapper loop, `exec` replacement / failure (`EXIT` + `execfail`) / virtual builtin, `command -pVv`, `builtin` no-external-fallback, bounded host-mount `ScriptRead`/`SourceRead`, `Frame::ScriptEnd` isolation & `#!` comment rule. *(Exit: Cases `17`–`28`, `39`, `45`, `46`, `49`, `50`; `>= 25` unit tests. L5 Case `77` stays `pending-l6a` until `L6a-4`: it also runs `read`.)* | `fiber.rs`+`vm.rs`+`array.rs` `+140/-35` (175); `program.rs`+`fdtab.rs` `+90/-15` (105); `dispatch_builtins.rs` `+390/-0` (390); `dispatch_tests.rs` `+210/-0` (210); `l6a.test.mjs`+`l6a-caps`+`l6a-security` `+210/-0` (210) | ~`1 090` (`<= 1 300`) | `+9.0 KB` est. (`<= +10 500 B` / `<= +3 700 B`) |
| **`L6a-4`** | **Stream input builtins (`read`, `mapfile`/`readarray`) & final lot gates** (`2` builtins / `3` names): `FdEntry`-derived readability across `Stdin`/`Input`/`ReadWrite`/`Null`/`Closed`/`<(cmd)`, host-mount `Pending::FdRead` suspension (§4.3 item 6), UTF-8 character scan, `read` `IFS` splitter, `mapfile -u`/`-O` linear sparse merge, two-phase transactional fd-offset commit, lot-wide perf & fuzz gates. *(Exit: all §6 cases; L5 Cases `37` and `77` both unexcluded here, `0` `pending-l6a`; `>= 25` unit tests, cumulative `>= 95`; all §7 Gates 1–8 green.)* | `fiber.rs`+`vm.rs`+`fdtab.rs`+`subst.rs` `+95/-15` (110); `read_builtin.rs` `+510/-0` (510); `read_tests.rs` `+220/-0` (220); `l6a.test.mjs`+`l6a-caps`+`l6a-perf`+`l6a-fuzz` `+340/-0` (340) | ~`1 180` (`<= 1 300`) | `+8.5 KB` est. (`<= +10 000 B` / `<= +3 500 B`) |
| **Total** | **12 builtins (15 `bash:builtin:*` names) + `Dispatch::Script`** | Across 4 sequential PRs (each `<= 1 300` target, `<= 1 500` hard cap) | ~`4 300` | **`+27.5 KB` est. (`<= +33 000 B` raw / `<= +12 000 B` gzip)** |

**Pre-authorized split seams:** if `L6a-1` approaches `1 300` lines, split `-p`/`-f`/`-F` listing formatters into `L6a-1b`; if `L6a-3` approaches `1 300` lines, land `command` + `builtin` + `eval`/`source` caps in `L6a-3a` and `exec` + `Dispatch::Script` in `L6a-3b`; if `L6a-4` approaches `1 300` lines, land `read` in `L6a-4a` and `mapfile` + perf/fuzz in `L6a-4b`.

---

## 3. Allowed paths, read-only paths, divergences & merge order

### 3.1 Allowed paths (Room 2 create or modify)
- `kernel/src/fiber.rs` — L6a `Fail` variants (`StringLengthCtx`, `SourceBytesCtx`, `ElementsCtx`, `ScriptDepth`) for builtin-prefixed limit diagnostics, `Pending::ScriptRead` / `Pending::SourceRead` bounded host-mount read resumption (`L6a-3`, §4.3 item 1), `Pending::FdRead` bounded host-mount read resumption for `read` and `mapfile` / `readarray` on `FdEntry::ReadWrite` (`L6a-4`, §4.3 item 6), and shared `stdin_pos: KRc<Cell<u64>>`.
- `kernel/src/fiber/vm.rs` — remove L4-1 `DeclareFlags`/`exec_assign_builtin`/`apply_declare_item`, wire `decl.rs`, `unset.rs`, `dispatch_builtins.rs`, `read_builtin.rs`, add `Frame::ScriptEnd`, update `unwind_exit` (`run_exit_trap: bool`) and L5 §5.10.5 `exec` dispatch.
- New submodules under `kernel/src/fiber/`: `decl.rs`, `unset.rs`, `dispatch_builtins.rs`, `read_builtin.rs`, plus `decl_tests.rs`, `unset_tests.rs`, `dispatch_tests.rs`, `read_tests.rs`.
- `kernel/src/fiber/scope.rs`, `program.rs`, `fdtab.rs`, `subst.rs`, `array.rs`, `vars.rs`, `xform.rs` — `SavedCell` extensions & `declare -g` hidden-global update (`scope.rs`), `ShoptOpts.execfail` + linear sparse merge + `VarAttrs` flags (`array.rs`), `ProgKind::Script` & bounded source reader (`program.rs`), `FdEntry`-derived read/advance & `<(cmd)` fd registration (`fdtab.rs`, `subst.rs`), shared quoting (`xform.rs`).
- `kernel/src/fiber/fdtab_tests.rs` (if created by L5-3) — only if updating an L5 unit test superseded by §2.2.1 (`exec -- cmd`).
- `test/parity/l6a.test.mjs`, `test/l6a-coverage.test.mjs`, `test/l6a-caps.test.mjs`, `test/l6a-security.test.mjs`, `test/l6a-perf.test.mjs`, `test/l6a-fuzz.test.mjs` (auto-discovered by `tools/run-tests.mjs`; no `Makefile` edit).

### 3.2 Read-only paths
- `kernel/src/limits.rs`, `kernel/src/mem/**`, `kernel/src/glob/**`, `kernel/src/regex/**`, `kernel/src/num/**`, `kernel/src/format/**`, `kernel/src/fs.rs`, `kernel/src/shell.rs`, `kernel/src/cmd/**`, `kernel/src/glue/**`, `kernel/src/fiber/syntax/**`, `kernel/src/fiber/sites.rs`.
- `wit/**`, `host/**`, `harness/**`, `tools/**`, `Makefile`, `package.json`, `Cargo.toml`, `DIVERGENCES.md`, `test/cases/**`, `test/parity/exclusions.json`.

### 3.3 Prerequisites & BR exceptions
- **Prerequisites:** L3, L4 (`L4-1`–`L4-3`), L5 (`L5-1`–`L5-6`), L7a/L7b, L8a/L8b, L1d, L10a, and `build/wasm-opt` (`e6d1a4d`).
- **BR exceptions:** none planned. Touching any read-only path stops the slice and requires an approved `BR06a-EXn` entry in `BRANCH.md` with rationale, byte impact, and rollback.

### 3.4 Divergences
- Existing rows `V1`–`V16` on `main` and L5's 05/12 rows (including `EXIT`/`ERR` traps and GNU independent file offsets on `>f 2>f`) remain in force.
- **Binding owner-decided L6a divergences (05/12, §9.1 — Room 1 / conductor registers in `DIVERGENCES.md` using the next free `V` number before the consuming slice branches):**
  1. `D-L6a-1` (`upstream-defect`, `L6a-3`, Case `39`) — `exec [--] cmd [args...]` replaces the current shell/subshell on successful dispatch (later statements skipped, `EXIT`/`ERR` traps of that scope suppressed) and follows GNU Bash on resolution failure (`EXIT` trap fires and scope exits unless `shopt -s execfail` is set at top-level), superseding `just-bash@3.6.0`'s pass-through stub and `exec -- cmd` argument-drop bug.
  2. `D-L6a-2` (`upstream-defect`, `L6a-2`, Case `40`) — `unset X` (without `-v` or `-f`) targets variable/array/declared-unset `X` first and unsets function `X` only when no variable `X` exists, instead of deleting both simultaneously.
  3. `D-L6a-3` (`upstream-defect`, `L6a-4`, Case `41`) — `mapfile -u <fd>` / `readarray -u <fd>` reads and advances descriptor `<fd>` in `FdTable` instead of ignoring `-u <fd>` and reading fd `0` (`-C` and `-c` remain accepted with their argument and ignored).
- **Conductor-decided L6a divergence & sandbox rows (05/12 decide-and-trace under the owner's standing 05/12 policy, §9.3 — Room 1 / conductor registers in `DIVERGENCES.md` using the next free `V` number before the consuming slice branches):**
  - `P-L6a-1` (`exec` virtual builtin execution), `P-L6a-2` (`unset -n`, conductor `Q-L6a-1`), `P-L6a-3` (`command -v/-V` `$PATH` scripts, conductor `Q-L6a-2a`), `P-L6a-4` (`command -pv/-pV`, conductor `Q-L6a-2b`), `P-L6a-5` (`declare -g` under shadowing local), `P-L6a-6` (nameref resolution & `readonly` enforcement across builtins), `P-L6a-7` (`builtin` prohibiting external fallback), `P-L6a-8` (child-script process isolation, unwind barrier & `#!` `$LINENO`), `P-L6a-9` (`FdEntry`-derived read permissions & closed-fd diagnostics), `P-L6a-10` (unified UTF-8 character counting in `read -n`/`-N`), `P-L6a-11` (sparse negative subscript `max_index + 1 + idx` in `unset`), `P-L6a-12` (scalar `read` destination naming an array, conductor 06/12), `P-L6a-13` (`upstream-defect`, `L6a-2`, Case `57`: a cross-frame `unset` retires the caller's local for good through a `fully_unset` tombstone and a prefix temp-env `unset` peels the `Frame::Restore` entry for good by removing it from `undo`, so a later write or a second `unset` survives the return; conductor 06/12), and sandbox-limit rows `S-L6a-1` through `S-L6a-5`.
- Any observable difference from a recorded `just-bash@3.6.0` snapshot not covered by a registered `DIVERGENCES.md` row is a defect (EVOL D23).

---

## 4. State model, resource accounting, host-read safety, trap & fd contracts

### 4.1 Extended scope & variable state model (`scope.rs`, `array.rs`, `program.rs`)

```rust
// VarAttrs flags (kernel/src/fiber/array.rs — u8 bitmask, 0 B extra per entry):
impl VarAttrs {
    pub const EXPORTED: u8      = 1 << 0;
    pub const READONLY: u8      = 1 << 1;
    pub const INTEGER: u8       = 1 << 2;
    pub const LOWER: u8         = 1 << 3;
    pub const UPPER: u8         = 1 << 4;
    pub const NAMEREF: u8       = 1 << 5;
    pub const DECLARED: u8      = 1 << 6; // global declared-unset marker (`declare x` / `declare -g x`)
    pub const INERT_NAMEREF: u8 = 1 << 7; // `x='bad'; declare -n x`: never dereferences
}

// Extended SavedCell on L5's FuncFrame (kernel/src/fiber/scope.rs); L6a-1 lands every field below:
pub(crate) struct SavedCell {
    pub name: KBytes,
    pub scalar: Option<(KBytes, bool)>, // prior (value, exported) in Fiber.env
    pub array: Option<ShellArray>,      // prior Indexed or Assoc array (restores array kind too)
    pub was_exported: bool,             // prior VarAttrs::EXPORTED bit before local scope
    pub was_global_declared: bool,      // prior VarAttrs::DECLARED bit before local scope
    pub local_declared: bool,           // `name` is declared local in this frame: set by `local`/`declare`, cleared by same-frame `unset` (item 5)
    pub temp_env_revealed: bool,        // prefix temp-env binding was read/mutated before `local`
    pub fully_unset: bool,              // non-restoring tombstone set when `unset` retires this cell (item 5); Frame::Restore has no such flag
}

// Extended ShoptOpts (kernel/src/fiber/array.rs):
// Promotes `execfail` from L5's 43 stub shopt names to `pub execfail: bool` (default false, 12 effective shopts).

// Extended ProgKind & child-script isolation barrier (kernel/src/fiber/program.rs, vm.rs):
pub(crate) enum ProgKind {
    Eval,
    Source { prior_params: Option<[Option<KBytes>; 9]>, prior_argc_at: Option<(KBytes, KBytes)> },
    Trap,
    Script, // child VFS/host-mount executable script; counts against maxSourceDepth
}
```

1. **Zero-allocation construction invariant:** `ArrayStore`, `FdTable`, `Traps`, and `Vm` allocate nothing new in `Shell::create` or `Fiber::spawn` (`M1` / `M2` invariant).
2. **Declared-unset bookkeeping (`DECLARED` vs `FuncFrame.cells`):**
   - Outside any function (or under `declare -g` when unshadowed), `declare x` / `typeset x` without `=` and with no existing scalar or array sets `VarAttrs::DECLARED` in `ArrayStore.attrs`. Assigning a value keeps or clears `DECLARED` redundantly (`env.contains_key` wins); `unset x` clears `VarAttrs::DECLARED` and `VarAttrs::EXPORTED`.
   - Inside a function (without `-g`), the first `local x` / `declare x` of a frame pushes a `SavedCell` onto the innermost `FuncFrame.cells` (recording `was_global_declared = attrs.has(DECLARED)` and `was_exported = attrs.has(EXPORTED)`, with `local_declared = true` and `fully_unset = false`). While `x` has an **active** `SavedCell` (`!fully_unset`, item 5) whose `local_declared` is `true`, `x` is locally declared even when `env.get(x)` and `arrays.get(x)` are `None`: `declare -p x` prints `declare <flags> x\n` and variable-first `unset x` recognises `x` as an existing variable. Same-frame `unset x` clears the local value, the local `EXPORTED` bit, and `local_declared`, and keeps the `SavedCell` active: `x` stays shadowed until the function returns, but `declare -p x` prints `not found` (Case `13#0`) until a later `local x` / `declare x` in that frame sets `local_declared` again.
3. **`declare -g` / `typeset -g` when a `local` shadows `<name>` (`P-L6a-5`, §9.3):**
   - Scan `Vm.frames` from outermost to innermost above the current `ScriptEnd` / `SubshellEnd` boundary for the **first (outermost)** `FuncFrame` containing a `SavedCell` for `<name>` (`!fully_unset`).
   - If **no** such `SavedCell` exists: `declare -g` operates directly on `Fiber.env`, `ArrayStore.arrays`, and `VarAttrs::DECLARED` / `EXPORTED`.
   - If an outermost `SavedCell` **does** exist: that `SavedCell` holds the hidden global binding shadowed by the active `local`! `declare -g` validates conversions/`READONLY` and applies scalar/array/append/`+x`/`-x`/`DECLARED` updates directly to **that outermost `SavedCell`'s `scalar`, `array`, `was_exported`, and `was_global_declared` fields**, leaving `Fiber.env[<name>]` and `ArrayStore.arrays[<name>]` (the active `local`) untouched while inside the function (`g=orig; f(){ local g=loc; declare -g g=newglob; echo in:$g; }; f; echo out:$g` prints `in:loc` then `out:newglob`). Global non-scoped attributes (`INTEGER`, `LOWER`, `UPPER`, `NAMEREF`, `READONLY`) update `ArrayStore.attrs` as in L5 §5.2 item 6.
4. **Restoration across EVERY unwind path:**
   - Popping a `FuncFrame` restores `cells` in **reverse declaration order**: `scalar` restores or removes `Fiber.env[name]`; `array` restores or removes `ArrayStore.arrays[name]` (preserving `Indexed` vs `Assoc` kind); `VarAttrs::DECLARED` is set to `was_global_declared`; if `!was_exported` and `EXPORTED` was added locally, `VarAttrs::EXPORTED` is cleared; global `READONLY`, `INTEGER`, `LOWER`, `UPPER`, `NAMEREF` stay as in L5 Case `6` (`l5/fn-attrs-global-quirk`). A cell with `fully_unset == true` is skipped (item 5). A `Frame::Restore` restores exactly the entries still present in its `undo` list: an entry peeled by `unset` (§5.5.1 item 3) was removed from that list and is never restored again.
   - This exact `FuncFrame` + `Frame::Restore` + `Frame::FdRestore` restoration runs identically across all seven unwind paths:
     1. Normal end of function body (`Frame::FuncFrame` pop);
     2. `return [n]` unwinding to `FuncFrame` or `ProgEnd(Source)`;
     3. `break [n]` / `continue [n]` unwinding across `FuncFrame` and `ProgEnd(Eval|Source)` (`exec_loop_jump`);
     4. `exit [n]` and `exec [--] cmd` unwinding to `SubshellEnd`, `StageEnd`, `SubstEnd`, `ScriptEnd`, or script top (`unwind_exit`);
     5. Body-contained / `eval`-/`source`-contained errors (`Nounset`, `Errexit`, POSIX-fatal, L5 §5.8.6);
     6. Uncontained script-fatal shell errors (`Readonly`, `ParamExit`, lexer error, bad `break`/`continue` count);
     7. `Status::LimitExceeded` (`exit 126`), `Aborted`, and `Deadline`: the failing builtin first rolls back its own uncommitted two-phase transaction (§4.2 item 5) so `ExecResult.env` on the terminated fiber has no half-applied local or prefix bindings.
5. **Cell life cycle — where `local_declared` and `fully_unset` live and when they apply:** both bits live on `SavedCell` and nowhere else; L5's `Frame::Restore { undo, remaining }` gains no field. `L6a-1` lands the struct above; only `unset` (`L6a-2`) ever clears `local_declared` or sets `fully_unset`.
   - **Active cell:** a `SavedCell` with `fully_unset == false`. It shadows the outer binding of `name` until its `FuncFrame` pops. Every lookup this spec calls *active* (the declared-local test of `declare -p` and of variable-first `unset`, the holder search of `unset`, the `declare -g` scan of item 3, the `local` listing) ignores cells with `fully_unset == true`.
   - **`local_declared`** (read only on an active cell): `true` from cell creation and after any later `local name` / `declare name` in the owning frame; `false` after a same-frame `unset name`. It never changes what the frame pop restores.
   - **`fully_unset`** is a **non-restoring tombstone**, and the *retire* step of `unset` (§5.5.1 item 3) is its only writer. Retire applies this cell's restoration at once — the per-cell restore of item 4, moving `scalar` / `array` out of the cell, so it allocates nothing and cannot fail on budget — then sets `fully_unset = true` and `local_declared = false`, and leaves the emptied cell in `cells` (`O(1)`, no `KVec` shift).
   - **Effect at frame pop:** the owning `FuncFrame` skips a tombstone. Its binding was restored when the cell was retired, so nothing is restored twice, and a value written to the revealed outer variable after the retire survives the return, as does a second `unset` of it. This is the GNU Bash behaviour and the registered divergence `P-L6a-13` (§9.3, Case `57#0`): `3.6.0` restores the pre-`local` scalar or array once more when the declaring function returns.
   - **Lifetime:** a tombstone is dropped with its frame. If the owning frame declares `name` again (`local name` / `declare name`) before it returns, the same cell is reused: it saves the then-visible binding and becomes active again (`fully_unset = false`, `local_declared = true`), which keeps L5's one-cell-per-name-per-frame rule.
   - **Temp-env suppression needs no flag:** when a retire leaves no active cell for `name`, or when a prefix temp-env `Frame::Restore` entry is itself the holder (§5.5.1 item 3), `unset` peels that `Frame::Restore` entry. Peeling removes the entry from `undo`, so that frame cannot restore the pre-call binding later — a later write to `name` or a second `unset` survives the return (`P-L6a-13`, §9.3, Case `57#1`; `3.6.0` restores the pre-call state again when the prefixed call finishes).

### 4.2 Complete resource accounting, transactional rollback & pre-allocation limits (`S3`, `S4`)

Every limit breach returns `Status::LimitExceeded` (`exit 126`) with `limit_name: Some(...)` and a builtin-specific stderr prefix (`bash: <ctx>: ...`), **never** fires `EXIT` or `ERR` traps, and leaves prior fiber bindings and shared fd offsets unchanged:

1. **Up-front work & memory charging (avoiding quadratic copying):**
   - **Linear sparse array merge (`O(M + N)` instead of `O(M * N)`):** Batch updates (`mapfile [-O]`, `read -a`, `declare`/`local`/`readonly` `a=(...)` and `a+=(...)`) NEVER call `KVec::try_insert` in a loop on a non-empty `ShellArray`. Instead:
     1. Collect the `N` incoming `(idx, val)` (or `(key, val)`) entries in `scratch`/`live`; if keys are not already strictly ascending (`mapfile -O` and `read -a` are already ascending!), charge `1 + (N as u64 * (1 + N.max(1).ilog2() as u64)) / 16` work units **before** `sort_unstable_by` and coalesce duplicate keys (last assignment wins);
     2. Compute the exact merged length `merged_len = |existing_keys ∪ new_keys|` in one `O(M + N)` two-pointer scan (`M = existing.len()`), charging `1 + (M + N) as u64 / 64` work units, and verify `merged_len as u64 <= maxArrayElements` (`Fail::ElementsCtx`) **before** allocating;
     3. Reserve `KVec::with_capacity_in(merged_len, &self.live)` (`maxLiveBytes`) and populate it in one `O(M + N)` merge pass!
   - **Sorting & listing (`declare`, `declare -p`, `declare -f/-F`, `local`, `export -p`, `readonly -p`):** Charge `1 + (K as u64 * (1 + K.max(1).ilog2() as u64)) / 16` work units and reserve the `K`-entry index slice in `scratch` **before** sorting `K` variable/function names. For each emitted entry, compute quoted byte length first (`1 + val.len() as u64 / BYTE_CHUNK as u64` work units), check `out_len_ok` (`Fail::Output` -> `maxOutputSize`), and stream line-by-line via `write_out(Chan::Stdout, ...)` without building one whole-environment string.
   - **Map lookups, shifts & Unicode case transforms:** `Env` / `KMap` mutations charge `Fiber::name_work(name.len(), map.len(), traversals) + removal_shift` work units before mutating. `-l` / `-u` UTF-8 case folding charges `1 + val.len() as u64 / BYTE_CHUNK as u64` work units before transforming and checks transformed UTF-8 byte length `<= maxStringLength` as bytes are appended (since Unicode case mapping can expand byte length, e.g. `ß -> SS`).
   - **State snapshots (`SubshellEnd`, `ScriptEnd`, `ArrayStore::try_clone_in`, builtin undo logs):** Sum entry count and byte volume across cloned maps/arrays, charge `1 + (entries + total_bytes / BYTE_CHUNK as u64)` work units **before** cloning, and allocate every buffer through `&self.live` (`maxLiveBytes`).

2. **`read` and `mapfile` / `readarray` stream limits:**
   - **Record byte length (`maxStringLength`, `I_STRING_LENGTH`, measured in UTF-8 bytes):**
     - `read`: while scanning from a local cursor `cursor = cur_pos`, check `line.len().saturating_add(chunk.len()) as u64 <= maxStringLength` before appending each character/escape (`Fail::StringLengthCtx("read")`, `stderr = "bash: read: string length limit exceeded (<cap> bytes)\n"`).
     - `mapfile`/`readarray`: before retaining each record (after NUL truncation and optional `-t` delimiter retention), check `record.len() as u64 <= maxStringLength` (`Fail::StringLengthCtx("mapfile")`, `stderr = "bash: mapfile: string length limit exceeded (<cap> bytes)\n"`).
   - **Element / field count (`maxArrayElements`, `I_ARRAY_ELEMENTS`):**
     - `read` (`-a` and multi-var `read v1 v2 ...`): check `fields.len() as u64 < maxArrayElements` before pushing each `IFS`-split field (`Fail::Elements`, `stderr = "bash: array element limit exceeded (<cap>)\n"`).
     - `mapfile`/`readarray`: check `lines.len() as u64 < maxArrayElements` on each retained line and `merged_len as u64 <= maxArrayElements` on `-O` sparse merge (`S-L6a-2`, `exit 126`, `limit_name = "maxArrayElements"`, `stderr = "bash: mapfile: array element limit exceeded (<cap>)\n"`).
   - **Scan work (`maxWorkUnits`):** Charge `1` work unit per record/line (including skipped `-s <count>` records in `mapfile`) plus `1` per `BYTE_CHUNK` (`256` B) scanned, before advancing the scan cursor.

3. **Sparse array index bounds (`MAX_SAFE_INT` = `9_007_199_254_740_991`):**
   - `ShellArray::Indexed` stores only populated `(u64, KBytes)` pairs; `maxArrayElements` bounds `v.len()`, never `max_index` (`a[999999999]=1` and `mapfile -O 4000000000` use `O(1)` memory).
   - Positive indexed subscripts above `MAX_SAFE_INT` (`S-L6a-5`) fail recoverably (`exit 1`, `bad array subscript`) in declaration operands `NAME[i]=v` (Group D Case `52`) and in `unset 'NAME[i]'` (Group D Case `47#1`); Case `16` stays strict parity and holds no subscript above `MAX_SAFE_INT`; `mapfile -O <origin>` where `<origin> < 0`, `<origin> > MAX_SAFE_INT`, or (`!lines.is_empty()` and `origin + (lines.len() - 1) > MAX_SAFE_INT`) fails before mutating `<array>` with `mapfile: invalid array origin\n` (`exit 1`, recoverable; `0` lines read at `origin == MAX_SAFE_INT` succeeds).

4. **Declaration `+=` and `eval` / `source` / `Dispatch::Script` source byte limits:**
   - **Scalar/element `+=` (`export`, `declare`/`typeset`, `local`, `readonly`):** Compute prospective UTF-8 byte length after case transform (`existing.len() + rhs.len()`) **before** allocating in `live`; if `> maxStringLength`, fail with `Fail::StringLengthCtx(<builtin>)` (`exit 126`, `limit_name = "maxStringLength"`, `stderr = "bash: <builtin>: string length limit exceeded (<cap> bytes)\n"`, `S-L6a-1`).
   - **`eval`:** Compute `total_bytes = args.iter().map(|a| a.len() as u64).sum::<u64>() + args.len().saturating_sub(1) as u64` **before** allocating the joined buffer:
     1. `total_bytes <= maxStringLength` -> else `Fail::StringLengthCtx("eval")` (`exit 126`, `"maxStringLength"`, `"bash: eval: string length limit exceeded (<cap> bytes)\n"`);
     2. `total_bytes <= maxSourceBytes` -> else `Fail::SourceBytesCtx("eval")` (`exit 126`, `"maxSourceBytes"`, `"bash: eval: script input size limit exceeded (<cap> bytes)\n"`);
     3. Reserve `total_bytes` in `&self.live` (`maxLiveBytes`, `exit 126`);
     4. Check `utf16_len(&joined) <= 1_000_000` -> else syntax error (`exit 2`).

5. **Two-phase transactional commit on variables, arrays & shared fd offsets:**
   - **Multi-operand declarations (`declare`, `typeset`, `local`, `readonly`, `export`):** Before mutating a variable for the first time in a builtin invocation, push its prior `(scalar, array, attrs, saved_cell_snapshot)` onto a per-invocation undo vector in `scratch`/`live`. All allocations for the new value/array complete before swapping into `env`/`ArrayStore`; if **any** operand in the command fails with `Status::LimitExceeded` (`maxStringLength`, `maxArrayElements`, `maxWorkUnits`, `maxLiveBytes`), replay the undo vector in reverse order before returning `Err(fail)`, restoring every earlier operand of that command! (Ordinary recoverable errors such as `declare 1bad=1 ok=2` keep `ok=2` and do NOT roll back.)
   - **`read` and `mapfile` / `readarray`:**
     - **Phase 1 (Prepare):** Validate all target names, nameref chains, array kinds, `READONLY` bits, and `FdEntry` readability. Scan input from `start_pos = fd_pos.get()` using a local `consumed: u64` variable (**never** mutating `fd_pos` during scan!). Materialize every final `KBytes` value and pre-allocate the replacement `EnvValue`s or merged `ShellArray::Indexed` in `&self.live` (plus pre-inserting any missing `Env` / `KMap` keys into a reserved slot).
     - **Phase 2 (Infallible Commit):** Once all work charges, string/element caps, and `live` allocations have succeeded, swap the prepared values/array into `env`/`ArrayStore` and execute `fd_pos.set(start_pos + consumed)` as the **final** step. On **any** limit failure (`maxStringLength`, `maxArrayElements`, `maxWorkUnits`, `maxLiveBytes`), Phase 2 never runs: destination variables/arrays and `fd_pos` (including all `dup` aliases `4<&3`) remain completely untouched!

### 4.3 Host-mount read safety & sandbox rules (`S1`, `S2`, `S7`, `S10`, `S11`)

1. **Bounded streaming reads on VFS & host mounts (`source`/`.` and `Dispatch::Script`):**
   - A `Stat`-derived `size` on a host mount is **not** authoritative because a host file may grow concurrently between `stat` and `readFileBuffer`. Verified against the frozen `wit/sentropic-bash.wit` (`read-req { path, offset, len }`) and `host/core/fs-batch.js` (`fileRange`, `serveFsBatch`):
     - **Authorization & symlinks:** If `shell.root.resolve_host_mount(path)` hits a host mount and `!shell.granted(G_HOST_FS)`, fail closed immediately (`Missing` -> `No such file or directory`, **zero** `HostReq` emitted, `S2`). In-VFS symlink chains are bounded by `MAX_SYMLINK_DEPTH = 40` (`Code::LinkLoop`) and `limit_link_hops` (`maxWorkUnits`); host-mount paths execute inside `fs-batch.js`'s revocable `FS_METHODS` membrane, which confines paths to the mount root and maps OS `ELOOP -> Code::LinkLoop`, `EACCES`/`EPERM -> Code::Permission`, `EISDIR -> Code::IsDirectory`, `ENOTDIR -> Code::NotDirectory`, `ENOENT -> Code::NotFound`. `source` / `.` reports every one of these `Code`s with the single diagnostic of §5.7.2 (`No such file or directory`, status `1`), on the VFS and on a host mount alike; `Dispatch::Script` keeps the §5.8.3 mapping.
     - **Enforcing byte limits during the actual read:** Let `cap = maxStringLength.min(maxSourceBytes)`. Both local `Vfs` reads and resumable `Pending::SourceRead` / `Pending::ScriptRead` host-mount batches request chunks of length `req_len = (cap - pos + 1).min(HOST_READ as u64) as u32` (paired at `offset == 0` with `BatchOp::Stat` to reject directories before reading). `fs-batch.js` `fileRange` transfers at most `req_len` bytes (`<= cap + 1` bytes total across the WIT boundary, even if the host file grew to gigabytes!).
     - On each received chunk `d`:
       1. Check `pos + d.len() as u64 <= maxStringLength` -> else abort read immediately with `Fail::StringLengthCtx(ctx)` (`exit 126`, `"maxStringLength"`, before copying into `live`);
       2. Check `pos + d.len() as u64 <= maxSourceBytes` -> else abort read immediately with `Fail::SourceBytesCtx(ctx)` (`exit 126`, `"maxSourceBytes"`);
       3. Charge `1 + d.len() as u64 / BYTE_CHUNK as u64` work units (`maxWorkUnits`) and reserve `d.len()` in `&self.live` (`maxLiveBytes`, `exit 126`) before appending `d`;
       4. Loop while `d.len() as u32 == req_len`; once EOF is reached, check `utf16_len <= 1_000_000` (`exit 2` on overflow) and parse.

2. **`exec` never spawns a host process (`S1`, `S2`).** `exec [--] cmd [args...]` resolves and executes strictly inside the kernel (virtual builtin, registered kernel command, granted custom command via `HostReq::Custom`, or in-kernel `Dispatch::Script`) and unwinds the current scope (§5.8.1).

3. **`command` and `builtin` resolve only sandbox entities (`S2`, `S7`).**
   - `builtin [--] <name>` dispatches strictly against the kernel's shell builtin implementations (`builtin_only = true`, §5.10): it **never** consults shell functions, `$PATH`, VFS scripts, or custom commands (`P-L6a-7`).
   - `command -v` / `command -V` consults only shell aliases (once L6b lands), the 21 shell keywords, the 59 shell builtins, defined functions in `Vm.functions`, registered kernel/custom commands in `Shell`, and executable non-directory files in `Vfs` (or a host mount only when `G_HOST_FS` is granted). Host `$PATH` and host OS binaries are never visible.

4. **Budgeted `O(1)`-stack wrapper redispatch (`command`, `builtin`, `exec`):**
   - `dispatch_builtins.rs` peels nested `command`, `builtin`, and `exec` invocations in a single `while` loop with `DispatchMode { skip_functions: bool, builtin_only: bool, default_path: bool, exec_replace: bool }` and slice cursor `idx: usize`:
     - Each wrapper iteration charges `1` work unit (`Fiber::charge_work(1)` -> `maxWorkUnits`), emits `bash:builtin:<wrapper>`, updates `DispatchMode`, advances `idx`, and `continue`s without adding a Rust stack frame or a `Vm.frames` entry.
     - Once `builtin` sets `builtin_only = true`, every subsequent word MUST be in the 59-entry `bash:builtin:*` table (`builtin command echo hi` and `builtin exec echo hi` are valid because `command` and `exec` are shell builtins; `builtin command ls` fails because `builtin_only` stays sticky or `command` clears `builtin_only` — in GNU bash, `builtin command ls` runs `command` as a builtin which then runs `ls`, so `command` resets `builtin_only = false` while `builtin ls` fails immediately with `not a shell builtin`!).

5. **Child-script isolation & hard unwind barrier (`Dispatch::Script`, `Frame::ScriptEnd`, `P-L6a-8`):**
   - When external resolution selects `Dispatch::Script` (regular file with `mode & 0o111 != 0`, not a `/bin/<n>` or `/usr/bin/<n>` stub of an active registered/custom command):
     1. **Depth check before read:** Check `source_depth < maxSourceDepth`; if exceeded, return `Fail::ScriptDepth(invoked_path)` (`exit 126`, `limit_name = "maxSourceDepth"`, `stderr = "bash: <invoked_path>: maximum nesting depth (<cap>) exceeded, increase executionLimits.maxSourceDepth\n"`, `S-L6a-3`).
     2. **Streaming bounded read & `#!` comment rule:** Read file via rule 1 above. **Never slice, parse, stat, or invoke a `#!` shebang line**: L3 lexes line 1 `#!...` as a standard `#` comment, keeping line 2 at `$LINENO == 2` (`P-L6a-8`; zero lookup of the interpreter path in VFS or on the host).
     3. **Isolated child-process state (`Frame::ScriptEnd`):** Save parent `Fiber` state (charging clone work/memory up front per §4.2 item 1) and install a fresh child-script environment:
        - **Variables:** Copy **only** `e.exported == true` entries from `Fiber.env` (which already includes prefix assignments `FOO=1 myscript`), set `PWD` to `cwd`, and increment `SHLVL` by `1` (default `"1"`). Unexported scalars, `ArrayStore.arrays`, `ArrayStore.attrs` (`READONLY`, `NAMEREF`, `INTEGER`, `LOWER`, `UPPER`, `DECLARED`), and `FuncFrame` local cells are **not** inherited (imported env entries start as plain writable exported scalars).
        - **Functions, traps, options:** `Vm.functions` = empty; `Traps` = empty (`exit: None, err: None, other: empty, running: 0`); `ShellOpts` = `ShellOpts::default()` (with `posix = true` iff `POSIXLY_CORRECT` is in exported env); `ShoptOpts` = `ShoptOpts::default()`.
        - **Positionals, `$0`, PID, fds:** `$0` = `invoked_path`, `current_source` = `invoked_path`, `params` = full `args` (`$1..$N` including `${10}+`, synced to `1..N`, `#`, `@`, `*`), `call_depth = 0`, `loop_depth = 0`, `bash_pid = shell.next_virtual_pid()`, `FdTable` = cloned with shared `KRc<Cell<u64>>` offsets on open descriptors (`fd_enter` sees inherited open fds; child fd mutations stay local to child).
     4. **Hard unwind barrier at `Frame::ScriptEnd`:**
        - `local` at top level of the child script sees `0` `FuncFrame`s above `ScriptEnd` and fails with `bash: local: can only be used in a function\n` (`exit 1`, recoverable).
        - `return [n]` at top level of the child script stops at `ScriptEnd` (never seeing caller `FuncFrame`s or `ProgEnd(Source)`) and fails with ``bash: return: can only `return' from a function or sourced script\n`` (`exit 1`, recoverable).
        - `break` / `continue` at top level of the child script stops its loop scan at `ScriptEnd`, sees `0` active loops (with `parent_has_loop = false`), and returns `0` without affecting any caller loop!
        - `exit [n]`, `exec cmd`, `errexit`, and script-fatal shell errors unwind **only** to `Frame::ScriptEnd`: they run the child script's own `EXIT` trap (unless suppressed by successful `exec` replacement), restore the parent's `env`, `arrays`, `attrs`, `functions`, `traps`, `opts`, `shopt`, `cwd`, `params`, `FdTable` (preserving shared `pos` advances on inherited fds!), and `Vm.cur`, and deliver the child's exit status as `self.last_exit` in the parent.
6. **Host-mount suspension of `read` and `mapfile` / `readarray` (`Pending::FdRead`, `L6a-4`):**
   - **When it applies:** only when the selected slot is `FdEntry::ReadWrite { path, pos }` and `shell.root.resolve_host_mount(path)` hits a host mount. `Stdin`, `Input` (a snapshot taken at open, L5 §4.4, including `<` on a host-mount file), `Null`, and a VFS-backed `ReadWrite` are served from kernel memory and never suspend.
   - **One variant for both builtins:** `Pending::FdRead` is a payload-free variant of `Pending` in `kernel/src/fiber.rs` (like L5's `Pending::RedirRead`), distinct from `Pending::SourceRead` / `Pending::ScriptRead`. The shared `fd_read_slice` helper (§8.2 item 4) returns `Flow::Host(Pending::FdRead, HostReq::FsBatch { mount_id, ops: [BatchOp::ReadFile { path, offset, len }] })`, and the `Pending::FdRead` resume arm hands the `Outcome` back to that helper. The Phase-1 state of the suspended builtin (parsed options, validated destinations, `start_pos`, `fetched`, `consumed`, the partial record, and the lines already retained) lives in one `KBox` job charged to `live` and owned by the builtin's frame on `Vm.frames`, never on the Rust stack.
   - **Bounded request:** each batch asks for `len = HOST_READ as u32` bytes (the chunk constant of item 1) at `offset = start_pos + fetched`, where `fetched` counts the bytes received so far by this invocation. No `Stat` size is trusted. For each received chunk `d`: charge `1 + d.len() as u64 / BYTE_CHUNK as u64` work units, reserve `d.len()` in `&self.live`, then scan it under the §4.2 item 2 checks (record byte length, element count, scan work). The builtin requests another chunk only while it still needs input and `d.len() as u32 == len`; a shorter chunk is EOF. At most `HOST_READ` bytes beyond the last scanned byte cross the WIT boundary, whatever the host file size.
   - **No commit across a suspension:** Phase 1 (§4.2 item 5) may span any number of `Pending::FdRead` round trips; `pos`, every `dup` alias of it, and the destination variables and arrays stay untouched until Phase 2. A limit failure, `Aborted`, or `Deadline` raised while suspended or after a resume drops the job and commits nothing. Phase 2 runs `pos.set(start_pos + consumed)`, so bytes fetched past the record delimiter (or past the `-n <count>`-th `mapfile` line) are not consumed and the next command reads them again.
   - **Fail closed (`S2`):** when `G_HOST_FS` is not granted, `Fiber::host_fs_batch` emits zero `HostReq`. That case, `Outcome::Denied`, and any `Code` returned by the read (`NotFound`, `Permission`, `IsDirectory`, `LinkLoop`, `Io`, ...) fail recoverably with the unreadable-descriptor diagnostic `bash: <builtin>: read error: <fd>: Bad file descriptor\n` (`exit 1`, 0 bytes consumed, nothing mutated; §5.11.3, §5.12.2). A VFS-backed `ReadWrite` read that returns a `Code` reports the same diagnostic.

### 4.4 Trap (`EXIT` / `ERR`) interaction matrix across L6a constructs

L5-4 implements `EXIT` and `ERR` traps (`spec/lots/L5.md` §4.5, §5.8.5). Every L6a construct interacts with `Traps` as follows:

| L6a Construct & Outcome | Current Scope `ERR` Trap | Current Scope `EXIT` Trap | Parent Scope `ERR` / `errexit` (when construct ran in `(...)`, `$(...)`, stage, or child script) |
|---|---|---|---|
| **Redirection-only `exec`** (`exec 3>f`, `exec --`) succeeding (`0`) | Does not fire | Does not fire | — |
| **Redirection failure on `exec`** (`exec </nosuch` or `exec </nosuch cmd`, `exit 1`) | Fires iff unexempt (non-POSIX); does not fire if POSIX-fatal | Fires iff POSIX-mode fatal unwinds scope | Normal status `1` propagation if inside subshell |
| **`exec [--] cmd` — successful replacement** (script, kernel/custom cmd, or virtual builtin runs and returns `rc`) | **Never fires** (even if `rc != 0`; shell was replaced) | **Never fires** (`unwind_exit(run_exit_trap = false)`) | Receives `rc`; parent `ERR` / `errexit` evaluates `rc` normally! (If `cmd` is a `Dispatch::Script`, the child script starts with empty traps and may install/fire its own traps.) |
| **`exec [--] cmd` — resolution failure** (`127` / `126`) with `execfail` **off** (or inside any subshell) | **Does not fire** (scope terminates on `exec` failure) | **Fires once** with `$? = 127` or `126` (`unwind_exit(run_exit_trap = true)`) | Receives `127` / `126`; parent `ERR` / `errexit` evaluates normally |
| **`exec [--] cmd` — resolution failure** (`127` / `126`) at top-level with `shopt -s execfail` | **Fires** iff unexempt (`$? = 127`/`126`); script continues | Does not fire at `exec` (fires normally when script later ends) | — |
| **Child VFS/host-mount script (`Dispatch::Script`)** | Starts with **empty** `Traps`; child `ERR` fires only if child runs `trap ... ERR` | Starts with **empty** `Traps`; child `EXIT` fires at `ScriptEnd` iff child ran `trap ... EXIT` and did not `exec`-replace | Parent `Traps` untouched during child; when child returns `rc != 0`, parent `ERR` / `errexit` fires iff unexempt |
| **`eval` and `source` / `.`** | Shares current scope's `Traps`; `trap` inside mutates current scope; non-zero statement/`return` fires `ERR` iff unexempt | Does **not** fire when `eval` or `source` returns to caller; fires iff `exit` or uncontained fatal error ends the enclosing shell/subshell | — |
| **L6a builtins (`declare`, `local`, `readonly`, `export`, `unset`, `command`, `builtin`, `read`, `mapfile`)** | Recoverable `exit 1` / `2` fires `ERR` iff unexempt | Fatal `readonly` assignment error (`exit 1`) or POSIX-fatal error unwinds scope and **fires `EXIT`** with `$? = 1` (no `ERR`) | Normal subshell exit propagation |
| **Any `Status::LimitExceeded` (`exit 126`), `Aborted`, or `Deadline`** | **Never fires** (`S3`, `S4`, `S6`) | **Never fires** (`S3`, `S4`, `S6`) | Terminates fiber immediately (`Step::Done`) |

---

## 5. Per-builtin behavioural specification (options, assignments, fds & errors)

### 5.0 Evidence basis, unified destination resolution & quoting conventions

**Basis tags (required on every option and error row):**
- `ref-test`: covered by a dedicated unit test in `just-bash@3.6.0` and verified in Room 1; pinned by snapshot in §6.
- `ref-oracle`: executed directly against the `just-bash@3.6.0` oracle in Room 1 and cross-checked with `3.6.0` source; pinned by snapshot in §6.
- `div-approved`: 05/12 binding owner decision (§9.1).
- `div-conductor`: 05/12 conductor decide-and-trace divergence or sandbox row (§9.3, under the owner's standing 05/12 policy).

**Unified nameref & destination resolution contract (applies across `declare`/`typeset`, `local`, `readonly`, `export`, `unset`, `read`, `mapfile`/`readarray`, `P-L6a-6`):**
1. **Rebinding vs dereferencing:** `declare -n r=t`, `local -n r=t`, `declare +n r`, and `unset -n r` operate on the nameref variable `r` itself (checking `READONLY` on `r`). Every other write or `unset` on a variable `r` carrying `VarAttrs::NAMEREF` (and not `INERT_NAMEREF`) resolves `r` through `resolve_nameref_for_assign` (`NAMEREF_MAX_CHAIN = 100`):
   - **Cycle or chain `> 100` links:** fails recoverably (`exit 1`) with `bash: <r>: circular name reference\n` (no state mutated, no fd bytes consumed; on `unset r` without `-n`, `unset` unsets `r` itself if cyclic, matching `3.6.0`).
   - **Empty target (`r=""`):** in scalar assignment (`r=v`, `declare r=v`, `export r=v`), if `v` is a valid identifier naming an existing scalar/array, sets `r`'s target to `v`, else is a no-op (`exit 0`); in `read r`, `read -a r`, or `mapfile r`, fails recoverably (`exit 1`) with ``bash: read: `': not a valid identifier\n`` / `mapfile: : not a valid identifier\n` before consuming input.
   - **Dangling valid target (`r=missing` or `r='arr[2]'`):** resolves to `missing` (or `arr` + subscript `2`); scalar write creates `missing`, `read -a` / `mapfile` creates indexed array `missing` (rejecting `r='arr[2]'` on `-a` / `mapfile` as `not a valid identifier`, `exit 1`).
   - **Readonly check on BOTH link and referent:** if `r` itself is `READONLY` when rebinding, or if the resolved base variable `T` has `VarAttrs::READONLY`, assignment builtins, `read`, and `mapfile` fail **fatally** (`exit 1`) with `bash: <T>: readonly variable\n` (`mapfile: <T>: readonly variable\n` for `mapfile`) before reading or mutating (`P-L6a-6`), while `unset` fails **recoverably** (`exit 1`) with `bash: unset: <T>: cannot unset: readonly variable\n`.
2. **Attribute transformations on scalar/element writes (`declare`/`typeset`, `local`, `readonly`, `export`):**
   - Look up `T`'s effective `VarAttrs` (after applying any `-i`/`-l`/`-u` flags on the current `declare` command):
     1. If `INTEGER` (`-i`): on `=`, evaluate RHS with L4 arithmetic (parse/syntax error -> `"0"` in `declare`/`typeset`, `L4` behavior); on `+=` in `declare`/`typeset`, parse existing value and evaluated RHS in base 10 (`i64` / `f64`) and format sum. (`local`, `export`, `readonly`, and `read` do not enable `-i`, and `read` stores raw split strings without evaluating arithmetic.)
     2. If `LOWER` (`-l`) or `UPPER` (`-u`): fold UTF-8 case (`xform.rs`) on assigned/appended text in `declare`/`typeset` and simple assignments (checking `maxStringLength` before committing).

**Shared output-quoting formats (`xform.rs` / `decl.rs`, `ref-oracle`):**
1. **ANSI-C control-byte quoting (`$'\a\b\t\n\v\f\r\e\'\\\NNN'`):** used iff the value contains any byte in `0x00..=0x1f` or `0x7f`; printable ASCII and UTF-8 bytes `>= 0x80` emit raw.
2. **Double-quoted declaration value** (`declare -p` scalars, `export`/`export -p`, indexed array elements): ANSI-C `$'...'` if any control byte is present; else `"..."` escaping `\`, `"`, `$`, and `` ` `` with `\`.
3. **Shell-word value** (bare `declare`/`typeset` and associative-array values in `declare -p`/`declare -A`): ANSI-C `$'...'` if any control byte is present; `''` if empty; unquoted if all bytes match `[a-zA-Z0-9_/.:\-@%+,=]`; else `'...'` with `'` escaped as `'\''`.
4. **Associative-array key in `declare -p` / `declare -A`:** always `'...'` with `'` escaped as `'\''`.

---

### 5.1 `declare` and `typeset` (Slice `L6a-1`)

`declare` and `typeset` share one implementation and identical diagnostics (invalid options and invalid scalar identifiers emit `bash: typeset: ...` even when invoked as `declare`, while `-p`, `-n`, and array-conversion errors emit `bash: declare: ...`, `ref-oracle`). Inside a function (above `ScriptEnd`/`SubshellEnd`), `declare`/`typeset` without `-g` binds in the innermost `FuncFrame` (§4.1). Option scanning inspects all arguments before `--`; bare `-` and `+` are no-op flag words; bundled flags (`-arx`, `+nx`) scan left-to-right.

#### 5.1.1 Option table (`declare` / `typeset`)

| Option | Behaviour | Basis | Case#Step |
|---|---|---|---|
| *(no options, no operands)* | Lists all set scalar variables (excluding `BASH_*` names and excluding indexed/associative arrays) sorted in UTF-8 byte order as `<name>=<shell_word_val>\n`; exit `0`. | `ref-oracle` | `1#0` |
| `-p` *(no operands)* | Lists all set scalars (excluding `BASH_*`; declared-but-unset scalars omitted) and all arrays (empty or non-empty) sorted by name: scalars as `declare <flags> <name>=<dq_val>\n` (`--` or `-` + subset of `ilnrux` in exact order `i l n r u x`), indexed arrays as `declare -a <name>=()` or `declare -a <name>=([idx]=<dq_val> ...)`, assoc arrays as `declare -A <name>=()` or `declare -A <name>=(['key']=<shell_word_val> ...)`. Combining `-a`, `-A`, `-r`, `-x`, `-n` intersects all active filters (logical AND; `-paA` outputs nothing). Exit `0`. | `ref-oracle` | `1#1`, `2#1`–`2#6` |
| `-p <name...>` *(with or without `-a/-A/-r/-x/-n`)* | Ignores filter flags (`declare -px x y` prints both `x` and unexported `y` if defined, `ref-oracle`!). Prints each named variable in `-p` format; a declared-unset scalar (`DECLARED` or active local `SavedCell` with `local_declared`) prints `declare <flags> <name>\n` (no `=`). Missing names emit `bash: declare: <name>: not found\n` and set sticky exit `1` while continuing remaining operands. | `ref-oracle` | `1#2`, `2#7`, `5#3` |
| `-a` | With 0 operands and no `-p`: lists all indexed arrays sorted by name in `declare -a` format, exit `0`. With operands: declares/initializes indexed array (`a=()`, `a=(...)`, `a+=(...)`, `a[i]=v`, bare `a`). If combined as `-aA`, `-A` wins on operand creation. | `ref-oracle` | `2#0`, `16#0` |
| `+a` | Suppresses array-literal parsing on `name=(...)` and `name+=(...)` operands of that command, storing `(...)` as a literal scalar string; bare `declare +a arr` without `=` leaves existing array elements intact. | `ref-oracle` | `3#0` |
| `-A` | With 0 operands and no `-p`: lists all associative arrays sorted by name in `declare -A` format, exit `0`. With operands: declares associative array (`(['k']=v ...)` keyed form or alternating `(k1 v1 k2 v2)` form; converts empty indexed array `()` to empty associative array). | `ref-oracle` | `2#0`, `5#4` |
| `-i` / `+i` | `-i` sets `VarAttrs::INTEGER`. `+i` is accepted and ignored (does not clear `INTEGER` in `3.6.0`). | `ref-oracle` | `3#1` |
| `-l` / `-u` | Mutually exclusive: `-l` sets `LOWER` and clears `UPPER`; `-u` sets `UPPER` and clears `LOWER` (last flag wins in `-lu` / `-ul`); transforms assigned/appended values (including `arr+=str` element `0`). | `ref-oracle` | `3#2` |
| `-r` / `+r` | `-r` marks target `READONLY` after applying any assignment; filters `-p` when 0 operands. `+r` is accepted and ignored (never clears `READONLY`). | `ref-oracle` | `2#4`, `3#5`, `5#6` |
| `-x` / `+x` | `-x` marks target `EXPORTED` (tracked on `SavedCell` if local and not previously exported); filters `-p` when 0 operands. `+x` clears `EXPORTED` while preserving value and suppresses `set -a` auto-export on that command (`+x -x` in one command leaves `EXPORTED` set). | `ref-oracle` | `2#3`, `3#3` |
| `-n` / `+n` | `-n` sets `NAMEREF`: `declare -n r=target` validates `target` (`""` or `ident([sub])?`) and stores `target` without dereferencing; bare `declare -n r` marks `r` (setting `INERT_NAMEREF` if existing non-empty value is not `ident([sub])?`). `+n` clears `NAMEREF` and `INERT_NAMEREF`, keeping the target string as `r`'s scalar value. | `ref-oracle` | `3#4`, `5#2` |
| `-g` | Inside a function, targets global scope — updating the hidden global slot on the outermost shadowing `SavedCell` when a `local` shadows `<name>` (§4.1 item 3, `P-L6a-5`). Outside a function, no-op. | `div-conductor` (`P-L6a-5`) / `ref-oracle` | `4#0`, `43#0` |
| `-f` / `+f` | `-f` with 0 operands lists all defined functions sorted by name as `<name> ()\n{\n    # function body\n}\n` (`D-L6a-4` owner parity decision), exit `0`. `-f <fn...>` outputs nothing and exits `0` iff all named functions exist, else `1`. `+f` is ignored. | `div-approved` (`D-L6a-4`, parity) | `4#1`, `4#2` |
| `-F` / `+F` | Checked before `-f` if both `-F` and `-f` are set. `-F` with 0 operands prints `declare -f <name>\n` sorted by name, exit `0`. `-F <fn...>` prints `<name>\n` for each existing function, nothing on stderr for missing ones, and exits `0` iff all exist, else `1`. `+F` is ignored. | `ref-oracle` | `4#3`, `4#4` |
| `--` | Ends option scanning; all subsequent arguments are variable/function operands. | `ref-oracle` | `3#6`, `5#1` |

#### 5.1.2 Error table (`declare` / `typeset`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case#Step |
|---|---|---:|---|---|---|
| Unknown `-<X>` option (outside `a A i l u r x n p f F g`) | `bash: typeset: -<X>: invalid option\n` | `2` | Recoverable | `ref-oracle` | `5#0` |
| Unknown `+<X>` option (outside `a n x r i f F`, e.g. `+A`, `+l`, `+u`, `+g`, `+z`) | `bash: typeset: +<X>: invalid option\n` | `2` | Recoverable | `ref-oracle` | `5#0` |
| Invalid variable identifier (`declare 1bad=1`, `declare a-b`, `declare -- -x=1`) | ``bash: typeset: `<name>': not a valid identifier\n`` | `1` | Recoverable (continues operands) | `ref-oracle` | `3#6`, `5#1` |
| Invalid nameref target (`declare -n r=@`, `declare -n r=1`) | ``bash: declare: `<target>': invalid variable name for name reference\n`` | `1` | Recoverable (continues operands) | `ref-oracle` | `5#2` |
| Cyclic nameref assignment (`declare -n a=b b=a; declare a=1`) | `bash: <name>: circular name reference\n` | `1` | Recoverable (continues operands) | `div-conductor` (`P-L6a-6`) | `44#1` |
| `declare -p <name>` when `<name>` is neither set, array, nor declared-unset | `bash: declare: <name>: not found\n` | `1` | Recoverable (continues operands) | `ref-oracle` | `5#3` |
| `declare -f <fn>` or `declare -F <fn>` when `<fn>` is undefined | *(empty)* | `1` | Recoverable | `ref-oracle` | `4#2`, `4#4` |
| Converting non-empty indexed array to associative (`declare -A idx` or `declare -A idx=(...)`) | `bash: declare: <name>: cannot convert indexed to associative array\n` | `1` | Recoverable (continues operands) | `ref-oracle` | `5#4` |
| Assigning array literal to existing associative array without `-A` (`declare assoc=(...)` or `declare -a assoc=(...)`; note bare `declare -a assoc` without `=` is a no-op on existing assoc in `3.6.0`) | `bash: declare: <name>: cannot convert associative to indexed array\n` | `1` | Recoverable (continues operands) | `ref-oracle` | `5#5` |
| Assigning (`=`, `+=`, `=(...)`, `+=(...)`, `[i]=`) directly or via nameref to a `readonly` variable | `bash: <target>: readonly variable\n` | `1` | **Fatal** (unwinds scope, runs `EXIT` trap) | `ref-oracle` / `div-conductor` (`P-L6a-6`) | `5#6`, `44#0` |
| Indexed subscript above `MAX_SAFE_INT` in a `NAME[i]=v` operand (`declare a[9007199254740992]=v`; `9007199254740991` is the last valid index) | `bash: line <L>: <name>[<sub>]: bad array subscript\n` | `1` | Recoverable (continues operands; the array is unchanged) | `div-conductor` (`S-L6a-5`) | `52#0` |
| Negative indexed subscript in a `NAME[i]=v` operand (`declare a[-1]=v`, `declare a[-5]=bad`) | *(empty)*: the operand assigns nothing and the array is unchanged (`3.6.0` quirk observed on the oracle; a plain `a[-9]=1` assignment keeps its L4 `bad array subscript` diagnostic) | `0` | — | `ref-oracle` | `16#0`, `16#1` |
| `+=` or array element exceeds `maxStringLength` | `bash: declare: string length limit exceeded (<cap> bytes)\n` | `126` | `LimitExceeded` (`maxStringLength`, transactional rollback) | `div-conductor` (`S-L6a-1`) | `48#1` |
| Array literal / append exceeds `maxArrayElements` | `bash: array element limit exceeded (<cap>)\n` | `126` | `LimitExceeded` (`maxArrayElements`, transactional rollback) | `ref-oracle` | `48#2` |

---

### 5.2 `local` (Slice `L6a-1`)

L5-1 (`spec/lots/L5.md` §5.2) owns `FuncFrame.cells`, the outside-function guard, and ignored flags (`-r -i -x -A -l -u`). L6a completes `-p`/no-arg listing, `SavedCell` declared-unset & export tracking, nameref target/readonly checks, and transactional `+=`/`=(...)` limit checks.

#### 5.2.1 Option table (`local`)

| Option | Behaviour | Basis | Case#Step |
|---|---|---|---|
| *(no operands, with or without `-p`)* | Lists variables declared local in the **innermost** `FuncFrame` that currently hold a set scalar value, sorted by name, as `<name>=<raw_value>\n` (raw unquoted value, no `declare` prefix); exit `0`. | `ref-oracle` | `6#0` |
| `-p` *(with operands, e.g. `local -p x=1`)* | `-p` is ignored when operands are present; operands are processed as ordinary `local` declarations. | `ref-oracle` | `6#0` |
| `-a` | Declares indexed array(s) in the innermost `FuncFrame` (`local -a arr` clears/initializes empty local indexed array; `local -a arr=(...)`). | `ref-oracle` | `6#1` |
| `-n` | Declares nameref (`VarAttrs::NAMEREF`); validates non-empty target syntax on `local -n r=target`. | `ref-oracle` | `6#1`, `7#3` |
| Any other `-<chars>` word without `=` (`--`, `-r`, `-i`, `-x`, `-A`, `-l`, `-u`, `-g`, `-z`) | `n`, `a`, `p` are extracted and all other flag characters (including `-` in `--`) are silently ignored (`L5` §5.2 item 3). | `ref-test` | `6#1` |

#### 5.2.2 Error table (`local`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case#Step |
|---|---|---:|---|---|---|
| Invoked outside any function (including top-level `(local x)` or top-level of a child script `ScriptEnd`) | `bash: local: can only be used in a function\n` | `1` | Recoverable | `ref-test` | `7#0`, `7#1`, `46#0` |
| Invalid identifier (`local 1x=3`, `local 1x`, `local +x`) | ``bash: local: `<arg>': not a valid identifier\n`` | `1` | Recoverable (continues operands) | `ref-oracle` | `7#2` |
| Invalid nameref target (`local -n r=@`) | ``bash: local: `<target>': invalid variable name for name reference\n`` | `1` | Recoverable (continues operands) | `ref-oracle` | `7#3` |
| Shadowing or assigning (`local R`, `local R=2`, `local R+=2`, `local R=(...)`) when `R` is `readonly` | `bash: <name>: readonly variable\n` *(note: bare `local R` without `=` succeeds in `3.6.0` keeping `R`'s readonly value; `local R=...` with assignment is **fatal**!)* | `1` | **Fatal** (unwinds scope, runs `EXIT` trap) | `ref-oracle` | `7#4` |
| `local x+=val` or `local a=(...)` exceeds `maxStringLength` / `maxArrayElements` | `bash: local: string length limit exceeded (<cap> bytes)\n` / `bash: array element limit exceeded (<cap>)\n` | `126` | `LimitExceeded` (transactional rollback) | `div-conductor` (`S-L6a-1`) | `48#1`, `48#2` |

---

### 5.3 `readonly` (Slice `L6a-1`)

#### 5.3.1 Option table (`readonly`)

| Option | Behaviour | Basis | Case#Step |
|---|---|---|---|
| *(no operands)* or `-p` *(no operands)* | Lists all set scalar variables carrying `VarAttrs::READONLY` sorted by name as `declare -r <name>="<escaped>"\n` (`\` -> `\\`, `"` -> `\"`); exit `0`. | `ref-oracle` | `8#0` |
| `-p <operand...>` *(operands present)* | `-p` is ignored when operands are present (`readonly -p R` marks `R` readonly and prints nothing, `ref-oracle`, exit `0`). | `ref-oracle` | `8#1` |
| `-a` / `-A` | With 0 operands falls through to readonly listing; with operands marks assigned scalar/array `READONLY` (`readonly a=(1 2)`, `readonly -A m=([k]=v)`). | `ref-oracle` | `8#0` |
| `--` | Ends option scanning; all subsequent words are operands. | `ref-oracle` | `8#0` |
| Other `-<opt>` before `--` (`-f`, `-z`) | Silently skipped during option scan; with 0 remaining operands prints readonly listing, exit `0`. | `ref-oracle` | `8#0` |
| Operands `NAME`, `NAME=v`, `NAME+=v`, `NAME=(...)`, `NAME+=(...)`, `NAME[i]=v` | Bare `NAME` marks `NAME` (or resolved nameref referent) `READONLY` even if unset or already readonly. Value forms resolve namerefs, check `READONLY` first, assign/append transactionally, then set `READONLY`. | `ref-oracle` / `div-conductor` (`P-L6a-6`) | `8#0`, `9#0`–`9#4`, `44#0` |

#### 5.3.2 Error table (`readonly`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case#Step |
|---|---|---:|---|---|---|
| Reassigning or appending (`=`, `+=`, `=(...)`, `+=(...)`, `[i]=`) directly or via nameref to an already-`readonly` variable | `bash: <target>: readonly variable\n` | `1` | **Fatal** (unwinds scope, runs `EXIT` trap) | `ref-oracle` / `div-conductor` (`P-L6a-6`) | `9#0`–`9#4`, `44#0` |
| Non-identifier operand (`readonly 1bad=x`, `readonly +r`) | Verified in `just-bash@3.6.0` (`readonly-invalid`): `readonly` performs no identifier regex check and records the key with `READONLY` (`exit 0`, empty stderr; reproduced as strict `3.6.0` parity). | `0` | — | `ref-oracle` | `9#5` |
| `readonly x+=val` / array literal exceeds `maxStringLength` or `maxArrayElements` | `bash: readonly: string length limit exceeded (<cap> bytes)\n` / `bash: array element limit exceeded (<cap>)\n` | `126` | `LimitExceeded` (transactional rollback) | `div-conductor` (`S-L6a-1`) | `48#1`, `48#2` |

---

### 5.4 `export` (Slice `L6a-1`)

#### 5.4.1 Option table (`export`)

| Option | Behaviour | Basis | Case#Step |
|---|---|---|---|
| *(no operands)* or `-p` *(no operands, without `-n`)* | Lists all exported scalar entries in `Fiber.env` (`BASH_ALIAS_*` excluded) sorted by name as `declare -x <name>=<dq_val>\n`; exit `0`. | `ref-test` | `10#0` |
| `-p <operand...>` *(without `-n`)* | `-p` is ignored when operands are present; exports operands normally (`export -p FOO=1` sets and exports `FOO`, printing nothing, `ref-oracle`). | `ref-oracle` | `10#1` |
| `-n` | Un-exports each operand while keeping its value (`export -n FOO`); `export -n FOO=bar` checks `READONLY`, sets `FOO=bar`, and clears `EXPORTED`. `export -n` with 0 operands is a no-op, exit `0`. | `ref-test` / `ref-oracle` | `10#0`, `11#2` |
| `--` | Ignored as an option word (`export -- FOO=bar` exports `FOO`; in `3.6.0` a subsequent `-n`/`-p` is still recognised, and any other `-<X>` word such as `-z` is treated as an operand and rejected as `not a valid identifier`). | `ref-oracle` | `11#1` |
| Operands `NAME`, `NAME=v`, `NAME+=v` (including when `NAME` is an array!) | Resolves namerefs (`P-L6a-6`). Bare `NAME` creates `env[NAME] = ""` if not in `env` (**even if `NAME` is an existing array**, leaving `ArrayStore.arrays[NAME]` intact while setting `env[NAME] = ""` and `EXPORTED`, verified on `3.6.0` `export-array`!). `NAME=v` and `NAME+=v` check `READONLY`, check `maxStringLength` before allocating, write scalar/element `0`, and set `EXPORTED`. | `ref-test` / `ref-oracle` | `10#0`, `10#2`, `48#0` |

#### 5.4.2 Error table (`export`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case#Step |
|---|---|---:|---|---|---|
| Invalid identifier (`export 1a=b`, `export a-b`, `export -z`, `export 'a[0]=1'`) without `-n` | ``bash: export: `<arg>': not a valid identifier\n`` | `1` | Recoverable in default mode (continues operands); **fatal in `set -o posix`** (unwinds scope, runs `EXIT` trap) | `ref-oracle` | `11#0`, `11#1`, `11#5` |
| Invalid identifier under `export -n` (`export -n 1bad B`) | ``bash: export: `<arg>': not a valid identifier\n`` | `1` | Recoverable in default mode (**stops immediately**: `B` stays exported, `ref-oracle`); **fatal in `set -o posix`** | `ref-oracle` | `11#2` |
| Assigning/appending (`=`, `+=`) directly or via nameref to a `readonly` variable | `bash: <target>: readonly variable\n` | `1` | **Fatal** (unwinds scope, runs `EXIT` trap) | `ref-oracle` / `div-conductor` (`P-L6a-6`) | `11#3`, `44#0` |
| `export NAME+=value` exceeds `maxStringLength` | `bash: export: string length limit exceeded (<cap> bytes)\n` | `126` | `LimitExceeded` (`maxStringLength`, transactional rollback) | `div-conductor` (`S-L6a-1`) | `48#0` |

---

### 5.5 `unset` (Slice `L6a-2`)

#### 5.5.1 Precedence, flag combinations, scoping & subscript rules
1. **Default variable-first target order (`D-L6a-2`, 05/12 owner decision, Case `40`):** In default mode (neither `-v` nor `-f` set), `unset <name>` checks whether `<name>` is a nameref or an existing variable (present in `Fiber.env`, present in `ArrayStore.arrays`, carrying `VarAttrs::DECLARED`, or holding an active `SavedCell` with `local_declared`). If so, it unsets **only** that variable, leaving any function `<name>` intact; otherwise it removes `Vm.functions[<name>]`.
2. **Option parsing & flag combinations (`-v`, `-f`, `-n`, `--`, `ref-oracle` + `Q-L6a-1`):**
   - Verified in `just-bash@3.6.0` (`unset-dd-and-mixed`): `unset` scans arguments left-to-right; `--` is **not** an option terminator in `3.6.0` (`unset -- x` emits ``bash: unset: `--': not a valid identifier\n``, sets sticky exit `1`, and still unsets `x`!), and standalone `-v` / `-f` switch the active mode for subsequent operands on the same command (`unset -f fn -v v` unsets function `fn` then variable `v`).
   - Under conductor decision `Q-L6a-1` (`P-L6a-2`), standalone `-n` and bundled combinations of `[vfn]+` (`-nv`, `-vn`) are recognised: `-n` sets `nameref_self = true` (variable mode, no dereference), `-v` sets `nameref_self = false` (variable mode, dereferences namerefs; last of `-n`/`-v` wins in `-nv` vs `-vn`? Note in GNU bash `-n` wins in both `-nv` and `-vn` — verified `nv:0:keep:[u]` and `vn:0:keep:[u]` in GNU Bash 5.3.9! So once `-n` is given, `nameref_self = true`!), while combining `-n` with `-f` on the same flag word (`-nf`) or switching `-f` after `-n` follows mode: `-nf` / `-vf` in one bundled word emits `bash: unset: cannot simultaneously unset a function and a variable\n` (`exit 1`, stops), whereas sequential `unset -f fn -v v` keeps `3.6.0`'s positional switch!
   - When `nameref_self` is active (`unset -n r`): if `r` has `VarAttrs::READONLY`, fail recoverably (`exit 1`) with `bash: unset: r: cannot unset: readonly variable\n` (leaving `r` and its referent untouched); otherwise clear `NAMEREF`/`INERT_NAMEREF` on `r` and unset `r` itself without dereferencing (even if `r`'s referent `R` is `readonly`, verified in GNU Bash 5.3.9!).
3. **Local `SavedCell` & prefix temp-env interplay (§4.1 item 5) — one holder per `unset`:** after nameref resolution and the `READONLY` check, a whole-variable `unset <target>` walks `Vm.frames` from the innermost frame outwards, stops at the current `ScriptEnd` / `SubshellEnd` boundary, and acts on the **first holder** of `<target>` it meets: a `FuncFrame` owning an active `SavedCell` for `<target>`, or a `Frame::Restore` whose `undo` list holds an entry for `<target>`. Exactly one of the four branches below runs; retire and peel charge the `Fiber::name_work` units of the frame pop they anticipate before they mutate anything.
   - **Same-frame `unset` (value-unset):** the holder is an active cell of the **current** (innermost) `FuncFrame`: delete `env[<target>]`, `arrays[<target>]`, and `EXPORTED`, set `cell.local_declared = false`, and keep the cell active so the shadowed outer binding remains hidden until function return. Exception: when `cell.temp_env_revealed` is true, retire the cell instead (its saved temp-env binding becomes visible again; no `Frame::Restore` entry is peeled).
   - **Cross-frame `unset` (dynamic cell-unset):** the holder is an active cell of an **outer** caller `FuncFrame`: *retire* that cell (§4.1 item 5), which restores the next outer scope's binding immediately and leaves a `fully_unset` tombstone in the owning frame. Then, if no active `SavedCell` for `<target>` remains inside the boundary, also peel the innermost `Frame::Restore` entry for `<target>` (if any) to reveal the pre-call global value. The reveal is final (`P-L6a-13`, `div-conductor`, §9.3): the declaring function skips the tombstone when it returns, so a value written to `<target>` after the retire survives that return, and so does a second `unset <target>`, which acts on the next holder or, when none is left, deletes the revealed binding (Case `57#0`). `3.6.0` reveals the same binding but restores the pre-`local` scalar or array again at that return. Cases `13#1` and `13#2` only read the revealed value, so they stay strict parity.
   - **Prefix temp-env `unset`:** the holder is a `Frame::Restore` entry (`v=temp cmd` where `cmd` runs `unset v`, with no nearer active cell): *peel* it — write the entry's saved prior binding back to `env` (or remove `env[v]` when the entry saved none) and delete the entry from `undo` — which reveals `v`'s underlying value. As with cross-frame retire, the peel is final (`P-L6a-13`, `div-conductor`, §9.3): because the entry was deleted from `undo`, `Frame::Restore` restores nothing for `v` when `cmd` finishes, so a value written to `v` after the peel, or a second `unset v`, survives `cmd`'s return (Case `57#1`). `3.6.0` reveals `v`'s pre-call state at `unset v` but restores that pre-call binding (or unsets `v` again when `v` was previously unset) when `cmd` finishes; Case `13#3` only reads the revealed value, so it stays strict parity. Active cells of outer frames are untouched: `x=G; g(){ unset x; }; f(){ local x=l; x=t g; echo "in:$x"; }; f; echo "out:$x"` prints `in:l` then `out:G`.
   - **No holder:** delete `env[<target>]` and `arrays[<target>]`, and clear `EXPORTED` and `DECLARED`.
4. **Array element subscripts `name[sub]`:**
   - Check `READONLY` on `name` (after nameref resolution of `name`): if readonly, fail recoverably (`exit 1`).
   - Unquoted `sub` equal to `@` or `*`: deletes the entire array `ArrayStore.arrays[name]` and scalar `env[name]`.
   - `name` is `ShellArray::Assoc`: `'lit'` strips single quotes (so `unset "m['@']"` deletes literal key `@` without deleting the whole array, `ref-oracle`!); `"..."` expands inner parameter/command/arith parts resumably; unquoted containing `$` expands word parts; plain literal is used verbatim; removes that key.
   - `name` is an explicit scalar (in `env`, or under `-v` also `DECLARED`/`local_declared`, and neither `Indexed` nor `Assoc`): fails with `bash: unset: <name>: not an array variable\n` (`exit 1`).
   - `name` is `ShellArray::Indexed` and `sub` is `'...'` or `"..."`: fails with `bash: unset: <sub>: not a valid identifier\n` (`exit 1`); if `name` does not exist at all, quoted `sub` is a silent no-op (`exit 0`).
   - Otherwise evaluate `sub` as arithmetic (`f64_trunc -> i64`; parse failure falls back to leading base-10 integer or `0`). `idx >= 0` (up to `MAX_SAFE_INT`) removes sparse key `idx as u64`. `idx < 0` resolves via `array::index_from_end(arr.max_index(), idx)` (`max_index + 1 + idx`, `P-L6a-11`, matching `${a[idx]}` and GNU bash!); if `arr` is empty or `max_index + 1 + idx < 0` (or `idx > MAX_SAFE_INT`), fails with `bash: line <L>: unset: [<idx>]: bad array subscript\n` (`exit 1`).

#### 5.5.2 Option table (`unset`)

| Option | Behaviour | Basis | Case#Step |
|---|---|---|---|
| *(no flags)* | Variable-first mode (`D-L6a-2`): unsets variable/array/declared-unset `<name>` if present, else function `<name>`. Zero args: no-op, exit `0`. | `div-approved` (`D-L6a-2`) | `12#0`, `13#0`–`13#3`, `14#0`, `40#0` |
| `-v` | Variable-only mode for subsequent operands (dereferences namerefs unless `-n` was also given). | `ref-test` | `12#1`, `14#1`, `40#0` |
| `-f` | Function-only mode for subsequent operands: removes `Vm.functions[arg]`; never errors on missing or non-identifier names. | `ref-test` | `12#1`, `15#0` |
| Variable-mode `unset <name>` retiring a caller's `FuncFrame` local or peeling a prefix temp-env `Frame::Restore` entry | Cross-frame retire / temp-env peel (§5.5.1 item 3): reveals the underlying binding at once and leaves a `fully_unset` tombstone (or removes the `Frame::Restore` entry from `undo`), so the return restores nothing. A later write to `<name>` and a second `unset <name>` both survive that return. | `div-conductor` (`P-L6a-13`) | `57#0`, `57#1` |
| `-n` *(and `-nv` / `-vn`)* | Nameref-self mode (`Q-L6a-1` / `P-L6a-2`): clears `NAMEREF` and unsets `<name>` itself without dereferencing its target. | `div-conductor` (`P-L6a-2`) | `42#0`, `42#1` |
| `--` | Treated in `3.6.0` as an operand, not an option terminator: emits ``bash: unset: `--': not a valid identifier\n`` (`exit 1`) and continues processing remaining operands (`ref-oracle`). | `ref-oracle` | `15#0` |

#### 5.5.3 Error table (`unset`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case#Step |
|---|---|---:|---|---|---|
| Invalid identifier in default/`-v`/`-n` mode (`unset 1bad`, `unset a-b`, `unset --`, `unset -z`) | ``bash: unset: `<arg>': not a valid identifier\n`` | `1` | Recoverable (continues operands; stays recoverable in `set -o posix`) | `ref-oracle` | `15#0` |
| Simultaneous `-v`/`-n` and `-f` in one flag word (`unset -vf x`, `unset -nf x`) | `bash: unset: cannot simultaneously unset a function and a variable\n` | `1` | Recoverable (stops immediately) | `div-conductor` (`P-L6a-2`) | `42#2` |
| Readonly variable, readonly array, nameref to readonly (without `-n`), or readonly nameref (with `-n`) | `bash: unset: <target>: cannot unset: readonly variable\n` | `1` | **Recoverable** (continues operands; never aborts script!) | `ref-oracle` / `div-conductor` (`P-L6a-2`) | `15#1`, `42#1` |
| Subscript on scalar variable (`s=1; unset 's[0]'`, `declare u; unset -v 'u[0]'`) | `bash: unset: <name>: not an array variable\n` | `1` | Recoverable (continues operands) | `ref-oracle` | `15#2` |
| Quoted string subscript on indexed array (`a=(1); unset "a['k']"`) | `bash: unset: <quoted_sub>: not a valid identifier\n` | `1` | Recoverable (continues operands) | `ref-oracle` | `15#3` |
| Out-of-bounds negative or `> MAX_SAFE_INT` subscript (`a=(1); unset 'a[-2]'`, `e=(); unset 'e[-1]'`, `unset 'a[9007199254740992]'`) | `bash: line <N>: unset: [<evaluated_idx>]: bad array subscript\n` | `1` | Recoverable (continues operands) | `ref-oracle` / `div-conductor` (`P-L6a-11` for negative, `S-L6a-5` for `> MAX_SAFE_INT`) | `15#4`, `47#0`, `47#1` |

---

### 5.6 `eval` (Slice `L6a-3`)

L5-5 (`spec/lots/L5.md` §5.9.1, §5.9.3) owns `ProgEnd(Eval)`, `maxSourceDepth` enforcement, control-flow pass-through, and error containment. L6a owns the complete option/error surface, shared fd-0 offset preservation with `read`/`mapfile`, and pre-allocation `maxStringLength`/`maxSourceBytes` checks (§4.2 item 4).

#### 5.6.1 Option table (`eval`)

| Option / Form | Behaviour | Basis | Case#Step |
|---|---|---|---|
| *(no args)* or whitespace-only joined args (`eval`, `eval ""`, `eval " \t "`) | No-op; preserves stdin offset; exit `0`. | `ref-test` | `17#0` |
| `--` *(as first arg)* | Consumes `--` and space-joins `args[1..]` for evaluation. | `ref-oracle` | `17#1` |
| `-` *(single dash as first arg)* | Treated as a command operand, NOT an option terminator (`eval -` dispatches `-` -> `127`). | `ref-oracle` | `17#1` |
| Unredirected vs redirected stdin | Unredirected `eval 'read a'` shares the enclosing scope's fd `0` (`pos` advances in place); `printf ... \| eval 'read a'` or `eval 'read a' < f` scopes fd `0` via `FdRestore` and restores outer fd `0` afterward. | `ref-oracle` | `32#1`, `32#2` |

#### 5.6.2 Error table (`eval`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case#Step |
|---|---|---:|---|---|---|
| Leading invalid option (`eval -x`, `args[0]` matching `^-.+` and `!= "--"`) | `bash: eval: <opt>: invalid option\neval: usage: eval [arg ...]\n` | `2` | Recoverable | `ref-oracle` | `17#2` |
| Parser syntax error in evaluated text (`eval 'for do done'`) | `bash: eval: Parse error at <L>:<C>: <msg>\n` | `1` | Recoverable | `ref-test` | `18#0` |
| Lexer error in evaluated text (`eval "echo 'open"`) | `bash: line <N>: <msg>\n` | `2` | **Fatal** (verified in `3.6.0` `eval-lexer`; runs `EXIT` trap) | `ref-oracle` | `18#1` |
| `source_depth >= maxSourceDepth` (shared across `eval`, `source`, `Dispatch::Script`, traps) | `bash: eval: maximum nesting depth (<cap>) exceeded, increase executionLimits.maxSourceDepth\n` | `126` | `LimitExceeded` (`maxSourceDepth`) | L5 row 7 (`sandbox`) | `50#0`, L5 `73` |
| Joined `eval` text exceeds `maxStringLength` or `maxSourceBytes` (§4.2 item 4) | `bash: eval: string length limit exceeded (<cap> bytes)\n` / `bash: eval: script input size limit exceeded (<cap> bytes)\n` | `126` | `LimitExceeded` (`maxStringLength` / `maxSourceBytes`, before join allocation) | `div-conductor` (`S-L6a-4`) | `49#0`, `49#1` |

---

### 5.7 `source` and `.` (Slice `L6a-3`)

L5-5 (`spec/lots/L5.md` §5.9.2) owns `ProgEnd(Source)`, `$PATH` + `cwd` lookup, `return` unwinding, and `$1..$9` restoration. L6a owns the complete option/error surface (including host-mount errors) and streaming byte-cap enforcement (§4.3 item 1). `.` is a POSIX special builtin (`set -o posix` persists prefix assignments on `.`), while `source` is not.

**One read-failure diagnostic (`ref-oracle`).** `just-bash@3.6.0` catches every failed `stat` or read of the sourced file and prints one text. L6a keeps that parity on the VFS and on a host mount: whatever `Code` the `stat` or the read returns (`NotFound`, `NotDirectory`, `IsDirectory`, `Permission`, `LinkLoop`, `Io`, ...), and whenever the host denies the request, `source` / `.` prints `bash: <filename>: No such file or directory\n` and returns `1`. `source` has no other read-failure text; the only other failure of the read is a limit failure (`exit 126`, the two limit rows of §5.7.2).

#### 5.7.1 Option table (`source` / `.`)

| Option / Form | Behaviour | Basis | Case#Step |
|---|---|---|---|
| `--` *(as first arg)* | Ends option scanning (`source -- -f.sh` sources `-f.sh`; `source --` with no second arg fails with exit `2`). | `ref-oracle` | `19#0`, `20#0` |
| Leading `-<opt>` other than `--` (`source -x`) | Treated literally as `<filename>` and searched in `$PATH` then `cwd`. | `ref-oracle` | `20#1` |
| `<file>` *(no extra args)* | Runs `<file>` in current shell environment; caller's `$1..$N`, `$#`, `$@` remain visible and mutable (`set --` inside `<file>` persists in caller). | `ref-oracle` | `19#1` |
| `<file> <arg1...>` | Temporarily replaces `$1..$9`, `$#`, `$@` for `<file>` and restores them on exit (`L5` §5.9.2). | `ref-test` | `19#2` |

#### 5.7.2 Error table (`source` / `.`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case#Step |
|---|---|---:|---|---|---|
| Missing filename (`source`, `.`, `source --`, `. --`) | `bash: source: filename argument required\n` *(always `source:`, even for `.`)* | `2` | Recoverable | `ref-test` | `20#0` |
| File missing, ungranted host mount, `NotDirectory` (`/f/sub`), or target is a directory | `bash: <filename>: No such file or directory\n` *(verified in `3.6.0` `source-notdir`)* | `1` | Recoverable | `ref-oracle` | `20#2` |
| In-VFS symlink loop (`/w/loop -> loop`, `Code::LinkLoop` once `MAX_SYMLINK_DEPTH = 40` hops are spent) | `bash: <filename>: No such file or directory\n` *(observed on the `3.6.0` oracle for `ln -s loop /w/loop; source /w/loop`)* | `1` | Recoverable | `ref-oracle` | §7 Gate 4 (`test/l6a-security.test.mjs`, link created with `bash.fs.symlink`) |
| Any other failed `stat` or read on a granted host mount (`Code::Permission` from `EACCES` / `EPERM`, `Code::LinkLoop` from OS `ELOOP`, `Code::Io`, a denied request) | `bash: <filename>: No such file or directory\n` *(same text as the two rows above: `3.6.0` maps every `source` read failure to it)* | `1` | Recoverable | `ref-oracle` | §7 Gate 4 (`test/l6a-security.test.mjs`) |
| Parse error in sourced file | `bash: <filename>: Parse error at <L>:<C>: <msg>\n` | `1` | Recoverable | `ref-oracle` | `20#3` |
| `source_depth >= maxSourceDepth` | `bash: source: maximum nesting depth (<cap>) exceeded, increase executionLimits.maxSourceDepth\n` | `126` | `LimitExceeded` (`maxSourceDepth`, checked before read) | `ref-oracle` | `50#0` |
| Sourced file exceeds `maxStringLength` / `maxSourceBytes` / `maxLiveBytes` during read (§4.3 item 1) | `bash: source: string length limit exceeded (<cap> bytes)\n` / `bash: source: script input size limit exceeded (<cap> bytes)\n` / `bash: memory limit exceeded\n` | `126` | `LimitExceeded` (enforced during streaming read) | `div-conductor` (`S-L6a-4`) | `49#2`, `49#3`, `51#5` |

---

### 5.8 `exec`, `shopt execfail`, and VFS/host-mount user scripts (Slice `L6a-3`)

#### 5.8.1 Three-way `exec [--] cmd [args...]` contract (05/12 owner decision `D-L6a-1` + `P-L6a-1`)
When `exec` has a command operand (superseding L5 §5.10.5 per §2.2.1), its redirections first apply persistently to `FdTable` (if any redirection fails, `cmd` does not run, prefix assignments are undone, `$?` = `1`, `ERR` fires iff unexempt, and the script continues unless `set -o posix` makes it fatal). Once redirections succeed, `exec` resolves `cmd` with `skip_functions = true` into three distinct cases:

1. **Case A — Successful command replacement** (`cmd` resolves to an executable VFS/host-mount script `Dispatch::Script`, a registered kernel command `Dispatch::Kernel`, or a granted custom command `Dispatch::Custom`):
   - Prefix assignments (`FOO=1 exec cmd`) remain exported in `cmd`'s environment.
   - `cmd [args...]` executes to completion inside the kernel (never spawning an OS process, `S1`/`S2`), producing exit status `rc`.
   - Immediately upon `cmd`'s completion, the enclosing shell scope unwinds via `unwind_exit(run_exit_trap = false)` with exit status `rc`: subsequent statements in the current script/subshell/stage/`$(...)`/child-script **never run**, and **neither `EXIT` nor `ERR` traps of the replaced scope fire** (§4.4). If inside `( ... )`, `$(...)`, `<(...)`/`>(...)`, a pipeline stage, or a child script, only that subshell/stage/script ends and the parent shell continues with `rc`.
2. **Case B — Command resolution failure** (`cmd` is missing -> `127`; slashed path missing or `NotDirectory` -> `127`; slashed path is a directory, lacks `0o111`, or fails `Code::Permission` -> `126`; custom command lacks `G_CUSTOM` -> `126`; or `cmd` is one of the 12 unimplemented builtins in the 59-set -> `127`):
   - Prefix assignments on `exec` are undone (while persistent redirections already opened on `exec` stay in `FdTable`, verified against GNU Bash 5.3.9).
   - **If `shopt -s execfail` is enabled AND execution is at top-level script scope** (no `SubshellEnd`, `StageEnd`, `SubstEnd`, or `ScriptEnd` on `Vm.frames`): the shell **does not exit**; `self.last_exit` is set to `127` or `126`; the `ERR` trap fires iff unexempt; execution continues at the next statement.
   - **Otherwise (`execfail` off, or inside any subshell/stage/`$(...)`/child-script):** the current scope unwinds via `unwind_exit(run_exit_trap = true)` with status `127` or `126`: **`ERR` does not fire**, and **that scope's `EXIT` trap DOES fire** with `$? = 127` or `126`!
3. **Case C — Virtual builtin execution (`P-L6a-1`, `sandbox` divergence in §9.3):**
   - In GNU Bash, `exec` invokes `execve` on `$PATH` (so `exec echo`/`exec true` execute `/usr/bin/echo`/`/usr/bin/true` while pure builtins like `exec cd` fail with `127`). Because `@sentropic/bash` has no host `/bin` binaries (`S1`, `S2`) and virtualizes utilities as shell/kernel builtins, when `cmd` names any **implemented** member of the 59-entry `bash:builtin:*` set (`echo`, `printf`, `pwd`, `true`, `false`, `:`, `cd`, `declare`, ...), `exec` executes that builtin in-kernel (`skip_functions = true`, emitting `bash:builtin:<cmd>`) and unwinds via Case A (`run_exit_trap = false`). The 12 unimplemented builtins in the 59-set emit `bash:builtin:<cmd>`, never fall back to external VFS scripts, and enter Case B (`127`).

#### 5.8.2 Option table (`exec`)

| Option / Form | Behaviour | Basis | Case#Step |
|---|---|---|---|
| *(redirections only, or `exec --` with 0 post-`--` args)* | Applies redirections persistently to `FdTable`, undoes prefix assignments, returns `0` (`L5` §5.10.5). | `ref-oracle` | `21#0`, `21#1` |
| `exec [--] <cmd> [arg...]` | `--` ends option scanning; applies persistent redirections and executes Case A, B, or C of §5.8.1. | `div-approved` (`D-L6a-1`) + `div-conductor` (`P-L6a-1`) | `39#0`–`39#6` |
| `-c`, `-l`, `-a <name>` | Deferred by conductor decision `Q-L6a-3` (§9.2, strict `3.6.0` parity): treated as command names -> Case B resolution failure (`bash: -c: command not found\n`, `exit 127`). | `ref-oracle` | `21#3` |

#### 5.8.3 Error table (`exec` & `Dispatch::Script`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case#Step |
|---|---|---:|---|---|---|
| Redirection failure on `exec` (`exec </nosuch [cmd]`) | `bash: <target>: No such file or directory\n` (or L5 §5.10.9 text) | `1` | Recoverable (fatal in `set -o posix`) | `ref-oracle` | `21#2` |
| Unslashed `<unknown>` not found (`exec nosuch` or `nosuch`) | `bash: <unknown>: command not found\n` *(verified in `3.6.0` `exec-missing-diag`)* | `127` | Normal call: recoverable; under `exec`: Case B (§5.8.1) | `ref-oracle` + `D-L6a-1` | `21#4`, `39#4`, `39#5` |
| Slashed path missing or `NotDirectory` (`./missing.sh`, `/f/sub`) | `bash: <path>: No such file or directory\n` *(verified in `3.6.0` `exec-notdir`)* | `127` | Normal call: recoverable; under `exec`: Case B (§5.8.1) | `ref-oracle` + `D-L6a-1` | `27#4`, `39#4` |
| Slashed path is a directory, lacks `0o111`, or host-mount `Permission` | `bash: <path>: Permission denied\n` | `126` | `Status::Completed` (recoverable for normal call; Case B under `exec`) | `ref-oracle` + `D-L6a-1` | `27#3`, `39#6` |
| Child script parser syntax error (`bad.sh`) | `bash: <resolved_path>: Parse error at <L>:<C>: <msg>\n` | `1` | Ends child script (`ScriptEnd`) only; caller continues with `$? = 1` | `ref-oracle` | `28#0` |
| Child script recursion `source_depth >= maxSourceDepth` (§4.3 item 5) | `bash: <invoked_path>: maximum nesting depth (<cap>) exceeded, increase executionLimits.maxSourceDepth\n` | `126` | `LimitExceeded` (`maxSourceDepth`, checked before read) | `div-conductor` (`S-L6a-3`) | `50#0`, `50#1` |
| Child script exceeds `maxStringLength` or `maxSourceBytes` during read (§4.3 item 1) | `bash: <invoked_path>: string length limit exceeded (<cap> bytes)\n` / `bash: <invoked_path>: script input size limit exceeded (<cap> bytes)\n` | `126` | `LimitExceeded` (`maxStringLength` / `maxSourceBytes`) | `div-conductor` (`S-L6a-4`) | `50#2`, `50#3` |

---

### 5.9 `command` (Slice `L6a-3`)

`command` executes `<cmd>` with `skip_functions = true` (iterative wrapper loop, §4.3 item 4), while `-v` / `-V` introspects command resolution (**preserving** shell function reporting in `-v`/`-V` even though execution mode bypasses functions, matching both `3.6.0` and GNU bash!). Leading `-` arguments before `--` are scanned left-to-right; bare `-` is a no-op option word; bundled flags (`-pv`, `-vV`) are supported.

#### 5.9.1 Option table (`command`)

| Option | Behaviour | Basis | Case#Step |
|---|---|---|---|
| *(0 args)*, `command --`, or `-p`/`-v`/`-V` with 0 operands | No-op; exit `0`, empty stdout/stderr. | `ref-oracle` | `22#0` |
| `command [--] <cmd> [arg...]` | Dispatches `<cmd> [arg...]` with `skip_functions = true` in `O(1)` stack space (hitting `bash:builtin:<cmd>` when in the 59-set). | `ref-oracle` | `22#1`; L5 `77` (from `L6a-4`) |
| `-p` | Uses default path `/usr/bin:/bin` (bypassing `$PATH` and `Shell.paths` hash cache) both when executing `<cmd>` (`ref-oracle`) and when searching external paths under `-v`/`-V` (`Q-L6a-2b` / `P-L6a-4`). | `ref-oracle` + `div-conductor` (`P-L6a-4`) | `22#2`, `45#1` |
| `-v <name...>` | Prints one concise line per found `<name>` without executing, checked in exact `3.6.0` order: alias `alias <n>='<v>'\n` -> 21 shell keywords `<n>\n` -> 59 shell builtins `<n>\n` *(before functions, `3.6.0` quirk!)* -> defined functions `<n>\n` -> slashed VFS/host-mount executable `<n>\n` -> first executable file or `/usr/bin`/`/bin` registered stub on effective `PATH` (`$PATH`, or `/usr/bin:/bin` under `-p`, `Q-L6a-2a`/`2b`, `P-L6a-3`/`4`), falling back to `/usr/bin/<n>` for registered commands when `/usr/bin` is absent. Empty `""` or missing `<name>` prints nothing and sets sticky exit `1`. | `ref-oracle` + `div-conductor` (`P-L6a-3`, `P-L6a-4`) | `23#0`, `24#0`, `45#0`, `45#1`; L5 `77` (from `L6a-4`) |
| `-V <name...>` | Verbose description (wins over `-v` in `-vV`/`-Vv`): alias `<n> is an alias for "<v>"\n`; keyword `<n> is a shell keyword\n`; builtin `<n> is a shell builtin\n`; function `<n> is a function\n` (no body); slashed executable `<n> is <n>\n`; `PATH`/registered match `<n> is <path>\n`. Missing non-empty `<name>` prints `<name>: not found\n` (no `bash: ` prefix!) and sets sticky exit `1`. | `ref-oracle` + `div-conductor` (`P-L6a-3`, `P-L6a-4`) | `23#1`, `23#2`, `24#1`, `45#0` |
| Unknown flag character in `-<chars>` (`command -z echo hi`) | Silently ignored in `3.6.0`; remaining options/command run normally. | `ref-oracle` | `22#1` |

#### 5.9.2 Error table (`command`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case#Step |
|---|---|---:|---|---|---|
| `command -v <missing>` or `command -v ""` or `command -V ""` | *(empty)* | `1` | Recoverable (continues operands) | `ref-oracle` | `24#0`, `24#1` |
| `command -V <missing>` (including non-executable file or directory) | `<missing>: not found\n` *(no `bash: ` prefix)* | `1` | Recoverable (continues operands) | `ref-oracle` | `24#1` |
| `command <missing>` (execution mode) | `bash: <missing>: command not found\n` (or `No such file or directory` `127` / `Permission denied` `126` if slashed) | `127` / `126` | Recoverable | `ref-oracle` | `22#3` |

---

### 5.10 `builtin` (Slice `L6a-3`)

#### 5.10.1 Option table (`builtin`)

| Option / Form | Behaviour | Basis | Case#Step |
|---|---|---|---|
| *(0 args)* or `builtin --` *(0 post-`--` args)* | No-op; exit `0`, empty stdout/stderr. | `ref-oracle` | `25#0` |
| `--` *(as first arg)* | Strips `--` and treats `args[1]` as the builtin `<name>`. | `ref-oracle` | `25#1` |
| `builtin [--] <name> [arg...]` | Checks `<name>` against the 59-entry `bash:builtin:*` table. If present, emits `bash:builtin:<name>` and dispatches **exclusively** to the kernel's shell builtin or kernel `echo`/`printf`/`pwd` handler (`skip_functions = true`, `builtin_only = true` — **never** consulting `$PATH`, VFS scripts, or custom commands, `P-L6a-7`!). | `ref-oracle` + `div-conductor` (`P-L6a-7`) | `25#1`, `45#2`; L5 `77` (from `L6a-4`) |

#### 5.10.2 Error table (`builtin`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case#Step |
|---|---|---:|---|---|---|
| `<name>` is not in the 59 shell builtins (`builtin ls`, `builtin fn`, `builtin ./s.sh`), OR leading `-<opt>` other than `--` (`builtin -n`) | `bash: builtin: <name>: not a shell builtin\n` | `1` | Recoverable | `ref-oracle` | `26#0` |
| `<name>` is one of the **12 unimplemented builtins** in the 59-set (`caller`, `ulimit`, `umask`, `times`, `kill`, `jobs`, `fg`, `bg`, `disown`, `suspend`, `fc`, `enable`) — **even if a VFS script `/usr/bin/<name>` or custom command `<name>` exists!** | Emits `bash:builtin:<name>` and returns `bash: <name>: command not found\n` directly **without** external fallback (`P-L6a-7`) | `127` | Recoverable | `div-conductor` (`P-L6a-7`) | `26#1`, `45#2` |

---

### 5.11 `read` (Slice `L6a-4`)

#### 5.11.1 Option parsing, numeric rules, UTF-8 character rules, `FdEntry` contract & `IFS` splitting
1. **Option scanning & missing/conflicting option arguments (`ref-oracle`):**
   - Options before `--` starting with `-` (`len >= 2`) scan left-to-right; `-d`, `-n`, `-N`, `-a`, `-p`, `-u`, `-t` consume the rest of the current word if non-empty, else `args[i + 1]`; `-i` consumes `args[i + 1]` when standalone (`j + 1 == opt.len()`).
   - **Missing trailing option argument:** if `-d`, `-n`, `-N`, `-a`, `-p`, `-u`, `-t`, or `-i` is at the end of the last word in `args` (`i + 1 == args.len()`), the option is a silent no-op (`ref-oracle`, verified `d:0:[hi]`, `n:0:[hi]`, `u:0:[hi]`).
   - **Conflicting flags:** repeated `-d`/`-n`/`-N`/`-a`/`-u`/`-t` overwrite the prior value; if both `-N` and `-n` were set, `-N` wins and ignores `-d`; if both `-N` and `-a <arr>` were set, `<arr>` is validated (identifier + `READONLY`) and left untouched while `-N` writes `var_names[0]` (or `REPLY`); if `-a <arr>` and `v1 v2` are given without `-N`, `v1 v2` are validated and left untouched while `-a <arr>` receives the split words.
2. **Exact numeric parsing (`ref-oracle`):**
   - `-n <s>` and `-N <s>`: JS `parseInt(s, 10)` rule — skip leading ASCII whitespace, optional `+`/`-`, require `>= 1` ASCII digit `[0-9]` (stopping at the first non-digit, so `"1.5"` parses as `1` in `3.6.0`!), saturate values `> u64::MAX` to `u64::MAX`. Non-numeric (`""`, `"abc"`, `"NaN"`, `"Infinity"`) or `< 0` (`"-1"`) sets `invalid_n = true` -> recoverable `exit 1`, empty stderr, before fd check or read.
   - `-u <s>`: same `parseInt(s, 10)` rule: non-numeric or `< 0` returns recoverable `exit 1` (empty stderr) during option scan; `>= u32::MAX` (`4_294_967_295`) fails at fd lookup with `bash: read: <s>: invalid file descriptor: Bad file descriptor\n` (`exit 1`).
   - `-t <s>`: JS `parseFloat(s)` rule — skip leading ASCII whitespace, parse finite decimal/scientific float or `[+-]?Infinity` (overflow -> `+/-Infinity`; unparseable `""`, `"abc"`, `"NaN"` -> `0.0`). `timeout == 0.0` (including `-0.0`): after destination & fd validation, clears `-a` array (or sets target vars / `REPLY` to `""`) without consuming input and exits `0`. `timeout > 0.0` (including `+Infinity`): reads buffered input immediately with zero `HostReq::Clock`/`Sleep` (`S11`). `timeout < 0.0`: `-1.0` acts as no timeout (`3.6.0` sentinel quirk); every other negative value (`-0.5`, `-2`, `-Infinity`) returns `exit 1` with empty stderr.
3. **Destination validation (before fd read):**
   - Collect `-a <arr>` (if set) and variable operands (defaulting to `["REPLY"]` when both are empty, plus `"REPLY"` when `-N` is set with no variable operands). Validate each syntax as `identifier(name)` (else recoverable `exit 1`: ``bash: read: `<name>': not a valid identifier\n``), then resolve namerefs and enforce `READONLY` (§5.0 `P-L6a-6`: cycle -> recoverable `exit 1`; empty nameref -> invalid identifier `exit 1`; `READONLY` -> **fatal** `exit 1`).
   - **Array destination, `-a` form (`3.6.0` parity, verified `read-assoc-dest`, Case `33#1`):** if `<dest>` is `ShellArray::Assoc`, `read -a <dest>` clears `<dest>` and stores the split words under decimal string keys `"0"`, `"1"`, ....
   - **Array destination, scalar form (`P-L6a-12`, follows GNU Bash, Case `56#0`):** a scalar destination that names an existing array — any `v_j` operand, the `-N` target, or `REPLY` — is written exactly like the plain assignment `<dest>=value`: key `"0"` of a `ShellArray::Assoc`, element `0` of a `ShellArray::Indexed`. Every other key or element is kept, and `env[<dest>]` is neither created nor updated, so `$<dest>`, `${<dest>[0]}`, and `declare -p <dest>` agree after the read. The `maxStringLength` check and the two-phase commit of §4.2 item 5 apply to that element write unchanged. (`3.6.0` stores a hidden scalar beside the untouched array, so `$m` and `${m[0]}` disagree; this is the registered divergence.)
4. **Complete `FdEntry` readability & shared-offset contract (applies identically to `read` and `mapfile`, `P-L6a-9`):**
   - Look up slot `fd` (`0` when `-u` omitted, else `<fd>`):
     - `FdEntry::Stdin`: reads `Fiber.stdin` from `Fiber.stdin_pos` (`KRc<Cell<u64>>`, shared with any `3<&0` dup).
     - `FdEntry::Input { data, pos }` (including `< f`, `1< f`, `2< f`, `3< f`, `<<EOF`, `<<<word`, and active `<(cmd)` process-substitution slots `10..63`): reads `data` from `pos.get()`; commits `pos.set(pos.get() + consumed)` on success (**even when `fd` is `1` or `2`**, deriving access strictly from `FdEntry`!).
     - `FdEntry::ReadWrite { path, pos }` (`0<>f`, `3<>f`): reads current file bytes of `path` (from `Vfs`, or from a host mount through the bounded, resumable `Pending::FdRead` reads of §4.3 item 6) from byte offset `pos.get()`; commits `pos.set(pos.get() + consumed)` on success. Separate `3<>f` and `4<>f` have independent `pos` cells; duped `4<&3` shares one `pos` cell (05/12 owner decision).
     - `FdEntry::Null` (`</dev/null`): readable 0-byte EOF stream.
     - `FdEntry::Stdout` | `FdEntry::Stderr` | `FdEntry::Output { .. }` (including `>(cmd)` write-only procsub fds): fails with `bash: <builtin>: read error: <fd>: Bad file descriptor\n` (`exit 1`, recoverable).
     - `FdEntry::Closed` or missing `user` slot (`fd >= 3`): if `-u <fd>` was explicit (including `-u 0` on closed `0<&-`), fails with `bash: <builtin>: <fd>: invalid file descriptor: Bad file descriptor\n` (`exit 1`); if `-u` was omitted on closed fd `0`, fails with `bash: <builtin>: read error: 0: Bad file descriptor\n` (`exit 1`, `P-L6a-9`).
5. **UTF-8 character & delimiter scanning (`P-L6a-10`):**
   - One character is **one valid UTF-8 Unicode scalar (`char`) or one malformed byte (`chunk.invalid()`, preserved raw without U+FFFD replacement)** across all fd kinds (`xform.rs:14`).
   - **`-N <nchars>`:** Reads `min(nchars, remaining_chars)` characters verbatim (`\` and `-d` ignored), checks UTF-8 byte length `<= maxStringLength`, assigns to `var_names[0]` (or `REPLY`) and `""` to `var_names[1..]`, commits `consumed` bytes, exits `0` iff `chars_read >= nchars`, else `1`.
   - **`-n <nchars>`:** Reads until `<delim>`, EOF, or `char_count == nchars` (`-n 0` consumes `0` bytes and exits `0`). When `!raw`, `\<newline>` (if `<delim>` is `\n`) consumes both bytes and counts `0` chars; any other `\X` consumes `\` + next char `X`, appends `X`, and counts `1` char. Exits `0` iff `char_count >= nchars || hit_delim`, else `1`, then runs step 6.
   - **Delimiter scan (default):** Active `<delim>` is `\0` when `-d ""`, else `<delim>` (default `\n`; multi-char `<delim>` in `3.6.0` never matches a single char and reads to EOF). When `!raw`, `\<newline>` is always skipped as line continuation; `\<delim>` appends literal `<delim>`; other `\X` keep `\` + `X` for step 6. On 0-byte EOF (`consumed == 0`), clears target vars (and `-a` array) and exits `1`; on partial-record EOF (`consumed > 0`, `!hit_delim`), populates targets via step 6 and exits `1`.
6. **Assignment & `IFS` field splitting (`REPLY` vs `-a` vs `v1 ... vk`):**
   - Implicit `REPLY` (no var operands, no `-a`): no `IFS` split; unescape `\(.) -> $1` if `!raw`; commit `REPLY`.
   - `-a <arr>`: split on `IFS` (`IFS=""` -> `[]` if empty else `[line]`; non-empty `IFS` strips leading/inter-word `IFS` whitespace `' '`/`'\t'`/`'\n'`, creates empty fields on leading or consecutive non-whitespace `IFS` chars, ignores a single trailing non-whitespace `IFS` char, and protects `\X` when `!raw`), checking `maxArrayElements` per field; unescape each word if `!raw`; commit `<arr>` + `fd_pos`.
   - Explicit `v1 ... vk`: split into at most `k` fields; assign unescaped `0..k-2` (or `""`) to `v_0..v_{k-2}`; for `v_{k-1}`, take `line[word_starts[k-1]..]`, strip trailing unescaped `IFS` whitespace (odd preceding `\` parity stops stripping when `!raw`), strip a single trailing unescaped non-whitespace `IFS` char iff no other non-whitespace `IFS` char appears earlier in that slice, unescape if `!raw`, and commit all `v_j` + `fd_pos`.

#### 5.11.2 Option table (`read`)

| Option | Behaviour | Basis | Case#Step |
|---|---|---|---|
| *(no options, no vars)* | Reads one `\n`-delimited line from fd `0` into `REPLY` without `IFS` splitting, unescaping `\`. | `ref-test` | `29#0` |
| `-r` | Raw mode: disables `\<newline>` continuation, `\` delimiter/IFS protection, and `\` stripping. | `ref-test` | `29#1`, `30#0` |
| `-d <delim>` | Terminates record at `<delim>` (`-d ''` terminates at `\0`; trailing `-d` with no arg is no-op). | `ref-test` / `ref-oracle` | `30#0`, `30#1`, `31#3` |
| `-n <nchars>` | Reads at most `<nchars>` UTF-8 characters (or until `<delim>`/EOF), then splits on `IFS` (`-n 0` succeeds immediately). | `ref-oracle` + `div-conductor` (`P-L6a-10`) | `31#0`, `31#1`, `31#2`, `55#0` |
| `-N <nchars>` | Reads exact `<nchars>` UTF-8 characters ignoring `-d`, `\`, and `IFS` (`-N` overrides `-n`). | `ref-test` / `div-conductor` (`P-L6a-10`) | `31#2`, `31#3`, `55#0` |
| `-a <array>` | Splits record on `IFS` into `<array>` at `0..N-1` (clears prior elements). | `ref-test` | `29#4`, `29#5`, `33#1` |
| `-u <fd>` | Reads from `<fd>` in `FdTable` (`FdEntry`-derived permissions, shared/independent `pos`, §5.11.1 item 4). | `ref-oracle` + `div-conductor` (`P-L6a-9`) | `32#0`, `34#3`, `54#0` |
| `-t <sec>` | Float timeout (`0` clears targets & returns `0` without reading; `> 0` / `Infinity` reads buffered input with 0 host calls; `-1` no-op; other `< 0` returns `1`). | `ref-oracle` | `33#0`, `33#1`, `34#5` |
| `-p <prompt>` | Consumes prompt arg; no-op in non-interactive mode. | `ref-test` | `33#0` |
| `-s`, `-e`, `-P`, `-i <init>` | Accepted and ignored (`-i` consumes next arg when standalone). | `ref-oracle` | `33#0` |
| `--` / unknown `-<ch>` | `--` ends option scanning; unknown flag chars (`-z`) are silently skipped. | `ref-oracle` | `33#0` |
| Scalar operand naming an existing array (`read m`, `read v m`, `read -N 2 m`) | Writes key `"0"` (associative) or element `0` (indexed) and keeps the other entries (§5.11.1 item 3). | `div-conductor` (`P-L6a-12`) | `56#0` |

#### 5.11.3 Error table (`read`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case#Step |
|---|---|---:|---|---|---|
| EOF (`0` bytes available, or delimiter/`-n`/`-N` count not reached before EOF) | *(empty)* | `1` | Recoverable (cleared on 0-byte EOF, populated on partial EOF) | `ref-test` | `29#6`, `30#3`, `31#2` |
| Invalid destination identifier (`read 1bad`, `read 'a[0]'`, `read -a 1bad`, or empty nameref target) | ``bash: read: `<name>': not a valid identifier\n`` | `1` | Recoverable (0 bytes consumed) | `ref-oracle` / `div-conductor` (`P-L6a-6`) | `34#0`, `53#2` |
| Cyclic nameref destination (`declare -n c1=c2 c2=c1; read c1`) | `bash: <name>: circular name reference\n` | `1` | Recoverable (0 bytes consumed) | `div-conductor` (`P-L6a-6`) | `53#1` |
| Readonly destination variable/array or nameref to readonly (`readonly R=1; read R`, `declare -n nr=R; read nr`) | `bash: <target>: readonly variable\n` | `1` | **Fatal** (unwinds scope, runs `EXIT` trap; 0 bytes consumed) | `ref-test` / `div-conductor` (`P-L6a-6`) | `34#1`, `34#6`, `53#0` |
| Invalid `-n <arg>`, `-N <arg>`, or `-u <arg>` (non-numeric or `< 0`) | *(empty)* | `1` | Recoverable | `ref-oracle` | `34#2` |
| Write-only `<fd>` (`Stdout`, `Stderr`, `Output`, `>(cmd)`), implicit closed fd `0`, or a failed backing-file read on `FdEntry::ReadWrite` (§4.3 item 6) | `bash: read: read error: <fd>: Bad file descriptor\n` | `1` | Recoverable | `ref-oracle` / `div-conductor` (`P-L6a-9`) | `34#3`, `54#0`; failed read: §7 Gate 4 |
| Closed or unopened `<fd>` under explicit `-u <fd>` (including `read -u 0` when `0<&-`, or `<fd> >= u32::MAX`) | `bash: read: <fd>: invalid file descriptor: Bad file descriptor\n` | `1` | Recoverable | `ref-oracle` / `div-conductor` (`P-L6a-9`) | `34#4`, `54#0` |
| Negative timeout `-t <neg>` (`< 0.0` and `!= -1.0`, e.g. `-t -0.5`, `-t -2`) | *(empty)* | `1` | Recoverable | `ref-oracle` | `34#5` |
| Record bytes exceed `maxStringLength` (§4.2 item 2) | `bash: read: string length limit exceeded (<cap> bytes)\n` | `126` | `LimitExceeded` (`maxStringLength`, transactional rollback) | `ref-oracle` | `51#0` |
| Split fields exceed `maxArrayElements` (§4.2 item 2) | `bash: array element limit exceeded (<cap>)\n` | `126` | `LimitExceeded` (`maxArrayElements`, transactional rollback) | `ref-oracle` | `51#1` |

---

### 5.12 `mapfile` and `readarray` (Slice `L6a-4`)

`mapfile` and `readarray` are aliases with identical behaviour and diagnostics (`mapfile:` without `bash: ` on identifier/origin/readonly errors, `bash: mapfile:` on `-u` fd errors and `LimitExceeded`). Default target array is `MAPFILE`. Each record is truncated at its first `\0` NUL byte when `<delim> != "\0"`; trailing `<delim>` is kept unless `-t` is set or `<delim> == "\0"`. When `origin == 0` (default or explicit `-O 0`, verified in `3.6.0` `mapfile-O0-keep`), `<array>` is cleared before inserting `0..lines.len()`; when `origin > 0`, existing elements outside `origin .. origin + lines.len()` are preserved via linear sparse merge (§4.2 item 1). Options are standalone words in `3.6.0` (unbundled).

#### 5.12.1 Option table (`mapfile` / `readarray`)

| Option | Behaviour | Basis | Case#Step |
|---|---|---|---|
| *(no options, optional `<array>`)* | Clears `<array>` (default `MAPFILE`) and reads all `\n`-delimited lines from fd `0` (keeping trailing `\n`, truncating each line at `\0`); commits `fd_pos`; exit `0`. | `ref-oracle` | `35#0` |
| `-t` | Strips trailing `<delim>` from every retained line. | `ref-oracle` | `35#1`, `35#2` |
| `-d <delim>` | `-d ""` uses NUL byte `\0` (never appending `\0` to stored elements); any non-empty `<delim>` matches that exact byte sequence as the record delimiter. | `ref-oracle` | `36#0`, `36#1` |
| `-n <count>` | Reads at most `<count>` retained lines after skipping (`parseInt` `<= 0` or non-numeric = `0` = unlimited); advances `fd_pos` **only** through the end of the `<count>`-th retained record! | `ref-oracle` + `D-L6a-3` | `36#2`, `41#0` |
| `-O <origin>` | Starts storing at sparse `u64` index `<origin>` (`0 ..= MAX_SAFE_INT`, non-numeric -> `0`); clears existing elements iff `<origin> == 0`, preserves outside `<origin> .. <origin> + lines.len()` when `<origin> > 0`. | `ref-oracle` | `36#3`, `37#0` |
| `-s <count>` | Discards the first `<count>` records before retaining lines (`<= 0` or non-numeric -> `0`; charges `1` work unit per skipped record). | `ref-oracle` | `36#2` |
| `-u <fd>` | **05/12 owner decision (`D-L6a-3`, Case `41`):** reads from `<fd>` in `FdTable` using the §5.11.1 item 4 `FdEntry` contract, advancing `<fd>`'s `pos` on commit. | `div-approved` (`D-L6a-3`) + `div-conductor` (`P-L6a-9`) | `41#0`–`41#2`, `54#0` |
| `-C <cb>`, `-c <q>` | Accepted along with their following option-argument word and ignored (`D-L6a-3`: implement `-u` only). | `div-approved` (`D-L6a-3`, parity) | `37#0` |
| `--` or unknown `-<opt>` | Skipped in `3.6.0`; the last non-`-` word sets `<array>`. | `ref-oracle` | `37#0` |

#### 5.12.2 Error table (`mapfile` / `readarray`)

| Condition | Exact `stderr` (`\n`-terminated) | Exit | Fatality | Basis | Case#Step |
|---|---|---:|---|---|---|
| Invalid array identifier (`mapfile 1bad`, `readarray 'a[0]'`, or empty nameref) | `mapfile: <name>: not a valid identifier\n` *(no `bash: ` prefix)* | `1` | Recoverable | `ref-oracle` / `div-conductor` (`P-L6a-6`) | `38#0`, `53#2` |
| Cyclic nameref destination (`declare -n c1=c2 c2=c1; mapfile c1`) | `bash: <name>: circular name reference\n` | `1` | Recoverable | `div-conductor` (`P-L6a-6`) | `53#1` |
| Negative or `> MAX_SAFE_INT` origin (`mapfile -O -1`, `mapfile -O 99999999999999999`, or `origin + lines - 1 > MAX_SAFE_INT`) | `mapfile: invalid array origin\n` *(no `bash: ` prefix)* | `1` | Recoverable (0 bytes consumed) | `ref-oracle` | `38#1` |
| Readonly target array or nameref to readonly (`readonly -a RO=(1); mapfile RO`, `declare -n nr=RO; mapfile nr`) | `mapfile: <target>: readonly variable\n` *(no `bash: ` prefix)* | `1` | **Fatal** (unwinds scope, runs `EXIT` trap; 0 bytes consumed) | `ref-oracle` / `div-conductor` (`P-L6a-6`) | `38#2`, `53#0` |
| Missing `-u` option argument (`mapfile -u` at end of args) | `bash: mapfile: -u: option requires an argument\n` | `2` | Recoverable | `div-approved` (`D-L6a-3`) | `41#2` |
| Non-decimal, negative, or `>= u32::MAX` `<fd>` under `-u <fd>` | `bash: mapfile: <arg>: invalid file descriptor specification\n` | `1` | Recoverable | `div-approved` (`D-L6a-3`) | `41#2` |
| Write-only `<fd>` under `-u <fd>` (`1`, `2`, `3>f`), implicit closed fd `0`, or a failed backing-file read on `FdEntry::ReadWrite` (§4.3 item 6) | `bash: mapfile: read error: <fd>: Bad file descriptor\n` | `1` | Recoverable | `div-approved` (`D-L6a-3`) + `div-conductor` (`P-L6a-9`) | `41#2`, `54#0`; failed read: §7 Gate 4 |
| Closed or unopened `<fd>` under explicit `-u <fd>` (`mapfile -u 9`, or `mapfile -u 0` when `0<&-`) | `bash: mapfile: <fd>: invalid file descriptor: Bad file descriptor\n` | `1` | Recoverable | `div-approved` (`D-L6a-3`) + `div-conductor` (`P-L6a-9`) | `41#2`, `54#0` |
| Single record exceeds `maxStringLength` (§4.2 item 2) | `bash: mapfile: string length limit exceeded (<cap> bytes)\n` | `126` | `LimitExceeded` (`maxStringLength`, transactional rollback) | `ref-oracle` | `51#2` |
| Retained lines or `-O` merged sparse keys exceed `maxArrayElements` (§4.2 item 2) | `bash: mapfile: array element limit exceeded (<cap>)\n` | `126` | `LimitExceeded` (`maxArrayElements`, transactional rollback) | `div-conductor` (`S-L6a-2`) | `51#3`, `51#4` |

---

## 6. Room-1 oracle cases (`test/cases/l6a/`) & row-to-step coverage matrix

Room 1 records all `57` cases (`1`–`38` strict `just-bash@3.6.0` parity with `divergence: null`; `39`–`57` Group D expected divergences carrying `divergence: "<V#>"` per the §9 decisions) using `capture: { coverage: true }`. **Single-slice rule:** every case belongs to exactly one exit slice and uses only builtins landed by that slice or an earlier one, so each slice passes its own cases without waiting for a later slice. The rule also places both L5 `pending-l6a` cases in `L6a-4`: L5 Case `37` needs `read`, and L5 Case `77` (`l5/dispatch-command-builtin`) runs `echo in | read` beside its `command` and `builtin` statements, so its snapshot cannot pass before the `read` builtin lands. The `command` and `builtin` rows that L5 Case `77` exercises are covered inside `L6a-3` by Cases `22`, `23`, and `25`.

### 6.0 Case → slice → status table

| Cases | Exit slice | Required features | Mode |
|---|---|---|---|
| `1`–`11`, `16` | `L6a-1` | `declare`/`typeset`, `local`, `readonly`, `export`, sparse high-index arrays | Strict parity |
| `43`, `44`, `48`, `52` | `L6a-1` | `declare -g` under shadowing local (`P-L6a-5`), nameref referent & `readonly` checks in `declare`/`export`/`readonly` (`P-L6a-6`), declaration `+=` & array caps (`S-L6a-1`), declaration subscript above `MAX_SAFE_INT` (`S-L6a-5`) | Group D (`div` / `sandbox`) |
| `12`–`15` | `L6a-2` | `unset` (`-v`, `-f`, `--`, cell-unset vs value-unset vs temp-env, dense & assoc subscripts, errors) | Strict parity |
| `40`, `42`, `47`, `57` | `L6a-2` | `unset` variable-first (`D-L6a-2`), `unset -n` (`P-L6a-2`), sparse negative subscript `unset` (`P-L6a-11`), `unset` subscript above `MAX_SAFE_INT` (`S-L6a-5`), cross-frame `unset` retire & temp-env peel surviving the return (`P-L6a-13`) | Group D (`div` / `sandbox`) |
| `17`–`28` | `L6a-3` | `eval`, `source`/`.`, `exec` redirs, `command`, `builtin`, basic VFS scripts | Strict parity |
| `39`, `45`, `46`, `49`, `50` | `L6a-3` | `exec` replacement/failure/`execfail`/virtual-builtin (`D-L6a-1`, `P-L6a-1`), `command -pv/-v` PATH (`P-L6a-3`/`4`), `builtin` no-fallback (`P-L6a-7`), child-script isolation/`#!` `$LINENO` (`P-L6a-8`), `eval`/`source`/script caps (`S-L6a-3`/`4`) | Group D (`div` / `sandbox`) |
| `29`–`38` + L5 Cases `37` and `77` | `L6a-4` | `read`, `mapfile`/`readarray` parity options, `IFS` split, `FdTable` offsets; unexcludes `l5/redir-loop-stdin-ownership` (#37) and `l5/dispatch-command-builtin` (#77) | Strict parity |
| `41`, `51`, `53`, `54`, `55`, `56` | `L6a-4` | `mapfile -u` (`D-L6a-3`), `read`/`mapfile` transactional caps & `maxLiveBytes` rollback (`S-L6a-2`), nameref referent & `readonly` checks in `read`/`mapfile` (`P-L6a-6`), `FdEntry` permissions (`P-L6a-9`), UTF-8 char `read` (`P-L6a-10`), scalar `read` destination naming an array (`P-L6a-12`) | Group D (`div` / `sandbox`) |

### 6.1 Group A — Slices `L6a-1` & `L6a-2` (`16` strict-parity cases)
1. `l6a/declare-print-scalars`: `replaceEnv: true`; **step 0:** `s1=plain; s2='a b'; s3=$'a\tb\n'; declare -i iv=4; declare -l lv=hi; declare -u uv=UP; export xv=1; readonly rv=2; declare unset_v; declare; echo --; typeset`; **step 1:** *(same setup)* + `declare -p`; **step 2:** `declare u1; f(){ local lu; declare -p u1 lu; }; f`.
2. `l6a/declare-print-arrays-filters`: `replaceEnv: true`; **step 0:** `declare -a ei=() pi=([0]=a [5]='b "c"'); declare -A em=() pm=(['k 1']='v 1' ["it's"]=ok); declare -a; echo --; declare -A`; **step 1:** `declare -pa`; **step 2:** `declare -pA`; **step 3:** `export ex=1; y=2; declare -px`; **step 4:** `readonly ro=2; declare -pr`; **step 5:** `t=1; declare -n nr=t; declare -pn`; **step 6:** `declare -rx both=3; declare -prx; declare -paA`; **step 7:** `export x=1; y=2; declare -px x y; echo s:$?` (pins named `-p` ignoring filter flags).
3. `l6a/declare-plus-flags-and-append`: **step 0:** `declare +a s=(1 2 3); arr=(x y); declare +a arr; echo "$s|${arr[*]}"`; **step 1:** `declare -i n=2+3; n+=4; declare +i n; n=1+1; echo "$n"`; **step 2:** `declare -l lw=AbC; lw+=DeF; echo "$lw"; declare -u lw; lw=hi; declare -lu ul=LoW; arr=(hi); declare -u arr+=there; echo "$lw|$ul|${arr[0]}"`; **step 3:** `set -a; declare +x loc_only=1; set +a; export ex=1; declare +x ex=2; declare +x -x reex=3; export -p`; **step 4:** `t=9; declare -n nr=t; declare +n nr; echo "$nr"; bad='1+1'; declare -n bad; echo "$bad"`; **step 5:** `readonly r=1; declare +r r; echo $?`; **step 6:** `declare - + ok=1; declare -- -bad=1; echo "s:$?|$ok"`.
4. `l6a/declare-functions-and-global`: **step 0:** `f(){ declare loc=1; declare -g glob=2; typeset tloc=3; }; loc=0; f; echo "$loc|$glob|${tloc-u}"`; **step 1:** `alpha(){ echo a; }; beta(){ :; }; declare -f; declare +f +F`; **step 2:** `alpha(){ :; }; declare -f alpha; echo a:$?; declare -f alpha missing; echo m:$?`; **step 3:** `alpha(){ :; }; beta(){ :; }; declare -F; declare -fF`; **step 4:** `alpha(){ :; }; declare -F alpha missing; echo m:$?`.
5. `l6a/declare-errors-and-conversions`: **step 0:** `declare -Z; echo a:$?; typeset +A; echo b:$?; declare +l; echo c:$?; declare +u; echo d:$?; declare +g; echo e:$?; declare +z; echo f:$?`; **step 1:** `declare 1bad=1 ok=2 -- -bad; echo "s:$?|$ok"`; **step 2:** `declare -n bad=@ okref=ok; echo s:$?`; **step 3:** `ok=1; declare -p ok nope; echo s:$?`; **step 4:** `a=(1); declare -A a; echo a:$?; declare -a empty=(); declare -A empty=([k]=v); declare -p empty`; **step 5:** `declare -A m=([k]=v); declare m=(1); echo a:$?; declare -a m=(1); echo b:$?; declare -a m; declare -p m`; **step 6:** `readonly R=1; declare R=2; echo unreachable`.
6. `l6a/local-listing-and-flags`: **step 0:** `inner(){ local c='sp ace'; local -p; }; outer(){ local b=2 a=1 unset_l; local; echo --; local -p; echo --; inner; local -p x=9; echo "x=$x"; }; outer`; **step 1:** `f(){ local -a arr=(x y); arr+=(z); local arr[5]=end; local s=ab; s+=cd; local -n nr=s; nr=ef; local -z -- -r g=ok; echo "${arr[*]}|${!arr[*]}|$s|$g"; }; f`.
7. `l6a/local-errors`: **step 0:** `local outside=1; echo s:$?`; **step 1:** `(local sub=1); echo s:$?`; **step 2:** `f(){ local 1bad=3 good=4 +x; echo "s:$?|$good"; }; f`; **step 3:** `f(){ local -n r=@; echo s:$?; }; f`; **step 4:** `readonly R=1; f(){ local R; echo "bare:$?:$R"; local R=2; echo no; }; f; echo unreachable`.
8. `l6a/readonly-listing-and-arrays`: `replaceEnv: true`; **step 0:** `readonly r1='a"b\c' r2=plain; readonly unset_ro; readonly; echo --; readonly -p; echo --; readonly -z -a; readonly arr=(1 2); readonly -A map=([k]=v); v=hi; readonly v+=there; idx=(); readonly idx[2]=ok; readonly -- after_dd=1; readonly r1; echo "ok:$?:$v:${arr[1]}:${map[k]}:${idx[2]}:$after_dd"`; **step 1:** `R=val; readonly -p R; echo "s:$?:$R"; declare -p R` (pins `readonly -p` with operands).
9. `l6a/readonly-errors`: **step 0:** `readonly R=1; readonly R=2; echo no`; **step 1:** `readonly R=1; readonly R+=2; echo no`; **step 2:** `readonly -a A=(1); readonly A=(2); echo no`; **step 3:** `readonly -a A=(1); readonly A+=(2); echo no`; **step 4:** `readonly -a A=(1); readonly A[0]=2; echo no`; **step 5:** `readonly 1bad=x; readonly +r; echo s:$?`.
10. `l6a/export-listing-and-ops`: `replaceEnv: true`; **step 0:** `export FOO='a"b$c' EMPTY; BAZ=1; export BAZ; export FOO+=_tail; export; echo --; export -p; export -n FOO; export -p; echo "$FOO"; export -n BAZ=updated; export -p; echo "$BAZ"; export -n; f(){ local lx=in; export lx; export -p; }; f; export -p`; **step 1:** `export -p DIRECT=1; echo "s:$?:$DIRECT"; export -p`; **step 2:** `arr=(1 2); export arr; rc=$?; export -p; declare -p arr; echo "s:$rc"` (pins `export` on array operand).
11. `l6a/export-errors-and-posix`: **step 0:** `export 1bad=1 GOOD=2; echo "s:$?|$GOOD"`; **step 1:** `export -z; echo z:$?; export -- OK=3; echo "$OK"`; **step 2:** `export A=1 B=2; export -n 1bad B; rc=$?; export -p; echo "s:$rc"` (captures `$?` before `export -p`!); **step 3:** `readonly R=1; export R=2; echo no`; **step 4:** `set -o posix; P1=a export E1=b; P2=c readonly R2=d; echo "$P1|$P2"`; **step 5:** `(set -o posix; export 1bad=1; echo unreachable); echo "posix_fatal:$?"` (pins POSIX fatal invalid `export`!).
12. `l6a/unset-basic-and-functions`: **step 0:** `unset; echo z:$?; A=1 B=2 C=3; export A; unset A B NONEXIST; export -p; echo "$A|$B|$C"`; **step 1:** `fn(){ echo hi; }; fn; unset -v fn; fn; v=2; unset -f fn -v v; echo "mix:$?:[${v-u}]"; unset -f missing_fn 1notident; echo u:$?; fn 2>/dev/null; echo f:$?`.
13. `l6a/unset-scoping-cells-tempenv`: **step 0:** `x=global; f(){ local x=loc; unset x; echo "in:[${x-u}]"; declare -p x 2>/dev/null; echo dp:$?; }; f; echo "out:$x"`; **step 1:** `x=global; g(){ unset x; }; f(){ local x=loc; g; echo "in:$x"; }; f; echo "out:$x"`; **step 2:** `x=g; h(){ unset x; }; m(){ local x=m; h; echo "m:$x"; }; top(){ local x=t; m; echo "t:$x"; }; top`; **step 3:** `x=global; f(){ unset x; echo "in:$x"; }; x=temp f; echo "out:$x"`. *(Steps 1, 2, and 3 only read the value revealed by the cross-frame or prefix temp-env `unset`; a write or a second `unset` after it is Group D Case `57`.)*
14. `l6a/unset-arrays-and-namerefs`: **step 0:** `a=(zero one two three); unset 'a[1]'; unset 'a[-1]'; echo "${!a[*]}:${a[*]}"; unset 'a[@]'; echo "${#a[@]}"; b=(1 2); unset 'b[*]'; echo "${#b[@]}"`; **step 1:** `declare -A d=([plain]=1 ['lit']=2 ['@']=at ["1],a[1"]=3); k='1],a[1'; unset -v 'd[plain]' "d['lit']" "d['@']" 'd["$k"]'; echo "${#d[@]}"; declare -A d2=(['@']=at [k]=v); unset 'd2[@]'; echo "${#d2[@]}"`; **step 2:** `t=val; declare -n r=t; unset r; echo "[${t-u}]|${r@a}"; declare -n dng=missing; unset dng; echo "dng:$?:${dng@a}"`.
15. `l6a/unset-errors`: **step 0:** `x=1; unset -- x; echo "dd:$?:[${x-u}]"; unset 1bad -z; echo s:$?; unset -f -- 1bad; echo f:$?`; **step 1:** `readonly R=1; readonly -a RA=(x); unset R 'RA[0]'; echo "alive:$?:$R:${RA[0]}"`; **step 2:** `s=scalar; declare u; unset 's[0]'; echo a:$?; unset -v 'u[0]'; echo b:$?`; **step 3:** `a=(1); unset "a['k']"; echo a:$?; unset "no_such_arr['k']"; echo b:$?`; **step 4:** `e=(); a=(1); unset 'e[-1]'; echo e:$?; unset 'a[-2]'; echo a:$?`.
16. `l6a/sparse-high-index-decl`: **step 0:** `a[999999999]=nine; declare -a b=([999999999]=first second); b+=(third); declare a[-1]=nine_upd; echo "${#a[@]}|${a[999999999]}|${#b[@]}|${!b[*]}|${b[1000000001]}"; declare -p a b`; **step 1:** `declare a[-5]=bad; echo s:$?`.

### 6.2 Group B — Slice `L6a-3` (`12` strict-parity cases)
17. `l6a/eval-options-and-blank`: **step 0:** `eval; echo $?; eval ""; echo $?; eval $' \t '; echo $?`; **step 1:** `eval -- echo dash-ok; eval - 2>/dev/null; echo d:$?`; **step 2:** `eval -x; echo x:$?; set -o posix; T=1 eval 'echo in:$T'; echo "out:[${T-u}]"`.
18. `l6a/eval-parse-and-lexer-errors`: **step 0:** `eval 'for do done'; echo after:$?`; **step 1:** `eval "echo 'open"; echo unreachable`.
19. `l6a/source-options-and-positionals`: `files: { "/w/-f.sh": "echo dash:$1\n", "/w/mut.sh": "echo seen:$#:$1\nset -- z\n" }`, `cwd: "/w"`; **step 0:** `source -- -f.sh arg1`; **step 1:** `set -- a b; . ./mut.sh; echo caller:$#:$1`; **step 2:** `set -- a b; . ./mut.sh x y; echo restored:$#:$1`; **step 3:** `set -o posix; P=1 . ./-f.sh p; Q=2 source ./-f.sh q; echo "$P|[${Q-u}]"`.
20. `l6a/source-errors`: `files: { "/w/bad.sh": "if then\n", "/w/f": "x", "/w/sub/k": "" }`, `cwd: "/w"`; **step 0:** `source; echo $?; .; echo $?; source --; echo $?; . --; echo $?`; **step 1:** `source -x; echo $?`; **step 2:** `source /nosuch.sh; echo $?; source ./sub; echo $?; source /w/f/child; echo $?`; **step 3:** `source ./bad.sh; echo after:$?`. *(No step builds a symlink: `ln` belongs to Lot L9b and is absent from L6a. The VFS symlink-loop check and the host-mount read-failure checks are direct assertions in `test/l6a-security.test.mjs`, §7 Gate 4; each one expects the same `No such file or directory` text.)*
21. `l6a/exec-redirs-and-errors`: **step 0:** `exec 3>/f; echo hi >&3; exec 3>&-; cat /f`; **step 1:** `P=1 exec --; echo "[${P-u}]:$?"`; **step 2:** `exec </nosuch; echo after:$?`; **step 3:** `(exec -c); echo c:$?` (subshell holds no statements after `exec -c` and no `EXIT` trap, so `3.6.0` and L6a both emit `bash: -c: command not found\n` and `c:127\n`); **step 4:** `(exec nosuch_cmd); echo nf:$?`.
22. `l6a/command-exec-and-p`: `files: { "/mybin/ls": { content: "echo fake-ls\n", mode: 493 } }`; **step 0:** `command; echo $?; command --; echo $?; command -p; echo $?; command -v; echo $?`; **step 1:** `echo(){ printf SHADOW; }; command echo real; command -- echo dd; command - -z echo ign; command command echo nested`; **step 2:** `PATH=/mybin:/usr/bin; ls; command -p ls`; **step 3:** `command nosuch_cmd; echo nf:$?`.
23. `l6a/command-v-and-V`: `files: { "/w/tool.sh": { content: "echo ok\n", mode: 493 } }`, `cwd: "/w"`; **step 0:** `myfn(){ :; }; true(){ :; }; command -v if cd true myfn ./tool.sh ls`; **step 1:** `myfn(){ :; }; true(){ :; }; command -V if cd true myfn ./tool.sh ls`; **step 2:** `command -vV echo; command -Vv echo`.
24. `l6a/command-not-found-errors`: `files: { "/w/noexec.sh": { content: "echo x\n", mode: 420 } }`, `cwd: "/w"`; **step 0:** `command -v nosuch ""; echo s:$?`; **step 1:** `command -V nosuch ./noexec.sh /w "" echo; echo s:$?`.
25. `l6a/builtin-dispatch`: **step 0:** `builtin; echo $?; builtin --; echo $?`; **step 1:** `true(){ echo F; }; echo(){ printf F; }; cd(){ echo F; }; builtin true; echo t:$?; builtin -- echo real; builtin cd /; pwd; builtin command echo via_cmd`.
26. `l6a/builtin-errors`: `files: { "/w/s.sh": { content: ":\n", mode: 493 } }`, `cwd: "/w"`; **step 0:** `fn(){ :; }; builtin ls; echo a:$?; builtin fn; echo b:$?; builtin ./s.sh; echo c:$?; builtin -n; echo d:$?`; **step 1:** `builtin caller; echo e:$?; builtin ulimit; echo f:$?`.
27. `l6a/vfs-script-path-and-shebang`: `cwd: "/w"`, `files` with `/mybin/greet` (`echo "0=$0|#=$#|args=$*"\ncd /\nexport EX=child\nexit 7\n`, `mode: 0o755`), `/mybin/ls` (`#!/usr/bin/python3\necho shadowed-ls\n`, `mode: 0o755`), `/mybin/oneliner` (`#!/bin/bash`, no `\n`, `mode: 0o755`), `/w/plain.sh` (`echo no\n`, `mode: 0o644`), `/w/f` (`x`, `mode: 0o644`); **step 0:** `PATH=/mybin:/usr/bin; export EX=parent; greet a "b c"; echo "st:$?|EX=$EX|pwd=$PWD"`; **step 1:** `PATH=/mybin:/usr/bin; ls`; **step 2:** `PATH=/mybin:/usr/bin; oneliner; echo o:$?`; **step 3:** `./plain.sh; echo p:$?; /mybin; echo d:$?`; **step 4:** `./missing.sh; echo m:$?; /w/f/sub; echo n:$?`. *(Shebang `$LINENO` and child isolation vs `3.6.0` are in Group D Case `46`!)*
28. `l6a/vfs-script-parse-error`: `files: { "/mybin/bad.sh": { content: "if then\n", mode: 493 } }`, `cwd: "/w"`; **step 0:** `PATH=/mybin:/usr/bin; bad.sh; echo after_bad:$?`.

### 6.3 Group C — Slice `L6a-4` (`10` strict-parity cases + L5 Cases `37` and `77`)
29. `l6a/read-basic-reply-and-ifs`: **step 0:** `printf '  lead  trail\a  \n' | { read; echo "[$REPLY]"; }`; **step 1:** `printf 'a\\nb\n' | { read -r v; echo "[$v]"; }`; **step 2:** `printf 'one   two\tthree  four  \n' | { read a b c; echo "<$a><$b><$c>"; }`; **step 3:** `printf 'only\n' | { read a b c; echo "<$a><$b><$c>"; }`; **step 4:** `printf '' | { IFS= read -a a; echo "${#a[@]}"; }`; **step 5:** `printf '  x y  \n' | { IFS= read -a a; echo "${#a[@]}:<${a[0]}>"; }`; **step 6:** `printf '' | { v=old; a=(1); read v; r1=$?; read -a a; echo "eof:$r1:$?:[$v]:${#a[@]}"; }`.
30. `l6a/read-delimiters-and-escapes`: **step 0:** `printf 'a\\:b:\\\nc:rest' | { read -d : x; read -r -d : y; echo "<$x><$y>"; }`; **step 1:** `printf 'a\0b\0' | { read -d '' x; read -d '' y; echo "$x|$y"; }`; **step 2:** `for s in '1 ax  ' '1 ax' '1 axx' '1 ax  x' '1 a\ '; do IFS='x ' read k rest <<< "$s"; printf '<%s>' "$rest"; done; echo`; **step 3:** `printf 'no_nl' | { read v; echo "$?:[$v]"; }; printf 'abc' | { read -d :: v; echo "$?:[$v]"; }`.
31. `l6a/read-n-and-N`: **step 0:** `printf 'abcdef\n' | { read -rn3 a; read -r b; echo "$a|$b"; }`; **step 1:** `read -n 0 z <<< 'abc'; echo "n0:$?:[$z]"; read -n 1.5 f <<< 'abc'; echo "f:$?:[$f]"; read -n 999999999999999999999 big <<< $'hi\n'; echo "big:$?:[$big]"`; **step 2:** `printf 'a\\bcde' | { read -n 3 v; echo "$?:[$v]"; }; printf 'a\\\nbc' | { read -n 3 v; echo "$?:[$v]"; }; printf 'ab\ncd' | { read -N 4 v extra; echo "$?:[$v]:[$extra]"; }; printf 'xy' | { read -N 5 v; echo "$?:[$v]"; }`; **step 3:** `printf 'a:bc' | { a=(keep); read -N 3 -n 1 -d : -a a v; echo "$?:[$v]:${a[0]}"; }; printf 'hi\n' | { read -d; echo "md:$?:[$REPLY]"; }; printf 'hi\n' | { read -n; echo "mn:$?:[$REPLY]"; }`.
32. `l6a/read-fd-and-eval-stdin`: **step 0:** `printf 'l1\nl2\nl3\nl4\n' >/f; exec 3</f; exec 4<&3; read -u 3 a; read -u 4 b; read c <&3; read -u 0 d </f; echo "$a|$b|$c|$d"; printf 'rw1\nrw2\n' >/rw; exec 5<>/rw; read -u 5 r1; read -u 5 r2; exec 6</dev/null; read -u 6 n; echo "rw:$r1|$r2|null:$?:[$n]"; read ps < <(echo from_ps); echo "ps:$ps"`; **step 1:** `{ eval 'read x'; read y; echo "$x|$y"; } <<< $'first\nsecond\n'`; **step 2:** `{ eval 'read x' <<< 'inner'; read y; echo "$x|$y"; } <<< 'outer'`.
33. `l6a/read-timeout-prompt-and-flags`: **step 0:** `printf 'keep\n' | { v=old; read -t 0 v; echo "t0:$?:[$v]"; read -t -0 v; echo "tm0:$?:[$v]"; read -t 0.5 -p 'P: ' -s -e -P -i init -z -- okvar; echo "t5:$?:[$okvar]"; }`; **step 1:** `arr=(1 2); read -t 0 -a arr <<< 'x'; echo "a0:$?:${#arr[@]}"; read -t abc v <<< 'x'; echo "nan:$?:[$v]"; read -t Infinity v <<< 'inf'; echo "inf:$?:[$v]"; read -t -1 v <<< 'neg1'; echo "n1:$?:[$v]"; v1=keep; read -a arr v1 <<< 'p q'; echo "av:${arr[*]}|$v1"; read -t <<< 'mt'; echo "mt:$?:[$REPLY]"; declare -A assoc=([k]=keep); read -a assoc <<< 'x y'; declare -p assoc`.
34. `l6a/read-errors`: **step 0:** `read 1bad; echo $?; read 'a[0]'; echo $?; read -a 1bad; echo $?`; **step 1:** `readonly R=old; printf x | read -a scratch -N 1 R; echo "pipe:$?:$R"`; **step 2:** `read -n -1; echo $?; read -n abc; echo $?; read -N -1; echo $?; read -u -1; echo $?; read -u abc; echo $?`; **step 3:** `read -u 1; echo $?; read -u 2; echo $?; exec 3>/out; read -u 3; echo $?`; **step 4:** `read -u 9; echo $?; read -u 4294967295; echo $?`; **step 5:** `read -t -2; echo $?; read -t -0.5; echo $?; read -t -Infinity; echo $?`; **step 6:** `readonly R=old; read R <<< x; echo unreachable`.
35. `l6a/mapfile-basic-and-readarray`: **step 0:** `printf 'l1\nl2\n' | { mapfile; printf '<%s>' "${MAPFILE[@]}"; echo; }`; **step 1:** `printf 'a\nb\nc' | { mapfile -t arr; echo "${#arr[@]}:${arr[*]}"; }`; **step 2:** `printf 'x\0hidden\ny\n' | { readarray -t r; echo "${#r[@]}:<${r[0]}><${r[1]}>"; }`.
36. `l6a/mapfile-options-d-n-O-s`: **step 0:** `printf 'a:b:c:' | { mapfile -d : keep; mapfile -d : -t trim <<< 'a:b:c:'; echo "<${keep[0]}><${trim[1]}>"; }`; **step 1:** `printf 'z1\0z2\0' | { mapfile -d '' z; echo "${#z[@]}:<${z[0]}><${z[1]}>"; }`; **step 2:** `printf '1\n2\n3\n4\n5\n' | { mapfile -t -s 1 -n 2 sub; echo "${sub[*]}"; mapfile -t -s -1 -n abc all <<< $'p\nq\n'; echo "${all[*]}"; }`; **step 3:** `a=([1]=keep1 [10]=keep10); mapfile -t -O 3 a <<< $'m3\nm4\n'; echo "${!a[*]}:${a[*]}"; mapfile -t -O 0 a <<< 'fresh'; echo "${!a[*]}:${a[*]}"`.
37. `l6a/mapfile-sparse-origin-and-ignored-flags`: **step 0:** `printf 'p\nq\n' | { mapfile -t -O 4000000000 -C cb -c 1 -z -- ignored big; echo "${#big[@]}|${!big[*]}|${big[4000000000]}|${big[4000000001]}"; declare -A assoc=([k]=keep); mapfile -t assoc <<< 'hi'; declare -p assoc; }`.
38. `l6a/mapfile-errors`: **step 0:** `mapfile 1bad; echo $?; readarray 'a[0]'; echo $?`; **step 1:** `mapfile -O -1 a; echo $?; mapfile -O 99999999999999999 a; echo $?; mapfile -O 9007199254740991 a <<< $'1\n2\n'; echo $?`; **step 2:** `readonly -a RO=(keep); mapfile RO <<< 'x'; echo unreachable`.

### 6.4 Group D — Expected divergences, sandbox limits & adversarial cases (`19` cases: `39`–`57`)
39. `l6a/div-exec-replacement-and-traps` (`D-L6a-1` + `P-L6a-1`, `L6a-3`): **step 0:** `trap 'echo EXIT_RAN' EXIT; trap 'echo ERR_RAN' ERR; exec echo replaced; echo unreachable` -> `replaced\n`, exit `0`; **step 1 (nested `exec` across subshell/parent traps):** `trap 'echo TOP_ERR' ERR; (trap 'echo SUB_EXIT' EXIT; trap 'echo SUB_ERR' ERR; exec false; echo no); echo "parent:$?"` -> `TOP_ERR\nparent:1\n`; **step 2 (pipeline stage `exec`, consumer is `cat` so the step needs no `L6a-4` builtin):** `exec echo left | cat; echo "pipe:$?"` -> `left\npipe:0\n`; **step 3 (`exec --` & prefix env on VFS script):** `files: { "/mybin/show": { content: "echo \"FOO=$FOO\"\nexit 4\n", mode: 493 } }`, `PATH=/mybin:/usr/bin; trap 'echo NO' EXIT; FOO=temp exec -- show; echo no` -> `FOO=temp\n`, exit `4`; **step 4 (resolution failure fires `EXIT` trap):** `(trap 'echo FAIL_EXIT:$?' EXIT; trap 'echo NO_ERR' ERR; exec nosuch_cmd 2>/dev/null; echo no); echo "rc:$?"` -> `FAIL_EXIT:127\nrc:127\n`; **step 5 (`shopt -s execfail` at top-level vs subshell):** `shopt -s execfail; trap 'echo TOP_ERR:$?' ERR; trap 'echo TOP_EXIT:$?' EXIT; FOO=t exec nosuch_cmd >/f 2>/dev/null; echo "cont:$?:[${FOO-u}]"; cat /f; (trap 'echo SUB_FAIL:$?' EXIT; exec nosuch_cmd 2>/dev/null; echo no); echo "sub:$?"`; **step 6 (permission `126` & unimplemented builtin `127`):** `files: { "/w/noexec": { content: ":\n", mode: 420 } }`, `cwd: "/w"`, `(trap 'echo E126:$?' EXIT; exec ./noexec 2>/dev/null); echo "a:$?"; (trap 'echo E127:$?' EXIT; exec caller 2>/dev/null); echo "b:$?"`.
40. `l6a/div-unset-var-first` (`D-L6a-2`, `L6a-2`): **step 0:** `both(){ echo fn_ok; }; both=val; unset both; echo "v=[${both-u}]"; both; unset -v both; both; unset both; both 2>/dev/null; echo "gone:$?"; declare decl_only; decl_only(){ echo fn2_ok; }; unset decl_only; decl_only`.
41. `l6a/div-mapfile-u-fd` (`D-L6a-3`, `L6a-4`): **step 0:** `printf 'one\ntwo\nthree\n' >/f; exec 3</f; mapfile -t -n 2 -u 3 part; read -u 3 rest; echo "${part[*]}|$rest"`; **step 1:** `printf 'a\nb\n' >/f; exec 4</f; readarray -t -u 4 all; echo "${#all[@]}"`; **step 2:** `mapfile -u; echo m0:$?; mapfile -u -1 a; echo e1:$?; mapfile -u abc a; echo e2:$?; mapfile -u 1 a; echo e3:$?; mapfile -u 9 a; echo e4:$?`.
42. `l6a/div-unset-nameref-flag` (`P-L6a-2`, `L6a-2`): **step 0:** `target=intact; declare -n ref=target; unset -n ref; echo "$target|[${ref-u}]|${ref@a}"; declare -n r2=target; unset -nv r2; declare -n r3=target; unset -vn r3; echo "$target|[${r2-u}]|[${r3-u}]"`; **step 1:** `readonly R=keep; declare -n ref=R; unset -n ref; echo "ok:$?:$R:[${ref-u}]"; t2=keep; readonly -n ro_ref=t2; unset -n ro_ref; echo "ro:$?:$t2:$ro_ref"`; **step 2:** `unset -vf x; echo "vf:$?"; unset -nf x; echo "nf:$?"`.
43. `l6a/div-declare-g-shadowed-local` (`P-L6a-5`, `L6a-1`): **step 0:** `g=orig; outer(){ local g=outer_loc; inner; echo "outer:$g"; }; inner(){ local g=inner_loc; declare -g g=newglob; declare -g g+=_tail; echo "inner:$g"; }; outer; echo "top:$g"; arr=(a); f(){ local -a arr=(loc); declare -g -a arr=(glob1 glob2); echo "in:${arr[*]}"; }; f; echo "out:${arr[*]}"`.
44. `l6a/div-nameref-readonly-and-cycles` (`P-L6a-6`, `L6a-1`; declaration builtins only, the `read`/`mapfile` half is Case `53`): **step 0 (readonly referent fatal across `declare`/`export`/`readonly`):** subshell-isolated fatal checks `(readonly R=keep; declare -n nr=R; declare nr=hack; echo no); echo d:$?`, `(readonly R=keep; declare -n nr=R; export nr=hack; echo no); echo x:$?`, `(readonly R=keep; declare -n nr=R; readonly nr=hack; echo no); echo r:$?`, plus valid `dest=old; declare -n nr=dest; export nr=new; echo "dest=$dest"`; **step 1 (nameref cycle):** `declare -n c1=c2 c2=c1; declare c1=x; echo d:$?`.
45. `l6a/div-command-v-path-and-builtin-isolation` (`P-L6a-3`, `P-L6a-4`, `P-L6a-7`, `L6a-3`): `files: { "/mybin/u.sh": { content: ":\n", mode: 493 }, "/mybin/ls": { content: "echo fake\n", mode: 493 }, "/usr/bin/caller": { content: "echo ESCAPE_CALLER\n", mode: 493 }, "/mybin/echo": { content: "echo ESCAPE_ECHO\n", mode: 493 } }`; **step 0:** `PATH=/mybin:/usr/bin; fn(){ :; }; command -v fn u.sh; command -V fn u.sh`; **step 1:** `PATH=/mybin:/usr/bin; command -v ls; command -pv ls; command -pV ls`; **step 2 (collision test for `builtin`):** `PATH=/mybin:/usr/bin; builtin echo safe; builtin caller; echo "caller:$?"`.
46. `l6a/div-child-script-isolation` (`P-L6a-8`, `L6a-3`; the `FdEntry` half is Case `54`): **step 0 (child script isolation, unwind barrier & `#!` `$LINENO`):** `files` with `/mybin/iso` (`#!/no/such/interp\necho "L=$LINENO|EX=${EX-u}|UN=${UN-u}|10=${10-u}|-=$-"\nfn 2>/dev/null; echo "fn:$?"\nlocal z=1; echo "loc:$?"\nreturn 7; echo "ret:$?"\nbreak\ntrap 'echo CHILD_EXIT' EXIT\n`, `mode: 0o755`), script `export EX=1; UN=2; set -e; fn(){ echo LEAK; }; trap 'echo PARENT_EXIT' EXIT; wrap(){ local UN=loc; for i in 1 2; do iso p1 p2 p3 p4 p5 p6 p7 p8 p9 p10; echo "iter:$i:$?"; done; }; PATH=/mybin:/usr/bin; wrap`.
47. `l6a/div-unset-subscript-bounds` (`P-L6a-11`, `S-L6a-5`, `L6a-2`; the UTF-8 `read` half is Case `55`): **step 0 (sparse negative subscript in `unset`, `P-L6a-11`):** `a=([0]=first [10]=last); unset 'a[-2]'; echo "keep:${!a[*]}:${a[*]}"; unset 'a[-1]'; echo "after:${!a[*]}:${a[*]}"; unset 'a[-12]'; echo "oob:$?"`; **step 1 (`unset` subscript above `MAX_SAFE_INT`, `S-L6a-5`):** `a=(x); unset 'a[9007199254740992]'; echo "big:$?:${#a[@]}"` -> stdout `big:1:1\n`, stderr `bash: line 1: unset: [9007199254740992]: bad array subscript\n`.
48. `l6a/div-cap-decl-export-append` (`S-L6a-1`, `L6a-1`): `env: { "x": "0123456789", "d": "0123456789" }`, `engine: { executionLimits: { maxStringLength: 16, maxArrayElements: 3 } }` (preloaded `env` + `7`-byte RHS so word expansion `7 <= 16` passes and the builtin check fires!); **step 0:** `keep=ok; export y=changed x+=abcdefg` -> `exit 126`, `limitName: "maxStringLength"`, `stderr` starts with `bash: export:`, same-fiber `res.env.keep === "ok"`, `res.env.y === undefined`, and `res.env.x === "0123456789"`; **step 1:** `declare d+=abcdefg` / `f(){ local l=0123456789; local l+=abcdefg; }; f` / `readonly r=0123456789; readonly r+=abcdefg` -> each `exit 126` with `bash: declare:` / `bash: local:` / `bash: readonly:`; **step 2:** `declare -a a=(1 2 3 4)` / `f(){ local -a a=(1 2 3 4); }; f` / `readonly -a a=(1 2 3 4)` -> each `exit 126`, `limitName: "maxArrayElements"`.
49. `l6a/div-cap-eval-source-bytes` (`S-L6a-4`, `L6a-3`): preloaded `files: { "/big.sh": "echo 01234567890123456789012345\n" }` (`32` B); **step 0 (`eval` `maxStringLength: 24` via two `12`-byte args so word expansion passes!):** `eval 'echo 0123456' '789012345678'` -> `exit 126`, `limitName: "maxStringLength"`, `stderr` starts with `bash: eval:`; **step 1 (`eval` `maxSourceBytes: 24`, `maxStringLength: 1024`):** `eval 'echo 0123456' '789012345678'` -> `exit 126`, `limitName: "maxSourceBytes"`, `stderr` starts with `bash: eval:`; **step 2 (`source` `maxStringLength: 24`):** `. /big.sh` -> `exit 126`, `limitName: "maxStringLength"`, `stderr` starts with `bash: source:`; **step 3 (`source` `maxSourceBytes: 28`, `maxStringLength: 1024` — outer script `. /big.sh` is `9` B `<= 28`!):** `. /big.sh` -> `exit 126`, `limitName: "maxSourceBytes"`, `stderr` starts with `bash: source:`.
50. `l6a/div-cap-mixed-depth-and-script-bytes` (`S-L6a-3`, `S-L6a-4`, `L6a-3`): preloaded `files` with `/a.sh` (`eval '. /b.sh'\n`), `/b.sh` (`/mybin/c.sh\n`), `/mybin/c.sh` (`#!/bin/sh\n. /a.sh\n`, `mode: 0o755`), `/mybin/self.sh` (`/mybin/self.sh\n`, a script that runs itself, `mode: 0o755`), `/mybin/oversrc.sh` (`echo 01234567890123456789012345\n`, `32` B, `mode: 0o755`); **step 0 (mixed `eval` + `source` + `Dispatch::Script` depth):** `. /a.sh` under `maxSourceDepth: 7` -> `exit 126`, `limitName: "maxSourceDepth"`; **step 1 (direct recursive VFS script):** `/mybin/self.sh` under `maxSourceDepth: 5` -> `exit 126`, `limitName: "maxSourceDepth"`, `stderr` starts with `bash: /mybin/self.sh:`; **step 2 (script `maxStringLength: 24`):** `/mybin/oversrc.sh` -> `exit 126`, `limitName: "maxStringLength"`, `stderr` starts with `bash: /mybin/oversrc.sh:`; **step 3 (script `maxSourceBytes: 28`, `maxStringLength: 1024` — outer script is `17` B `<= 28`!):** `/mybin/oversrc.sh` -> `exit 126`, `limitName: "maxSourceBytes"`, `stderr` starts with `bash: /mybin/oversrc.sh:`.
51. `l6a/div-cap-read-mapfile-rollback` (`S-L6a-2` + B8/B20 fd-alias & `maxLiveBytes` rollback, `L6a-4`): preloaded `files: { "/lines": "ok\n0123456789abcdef\nafter\n", "/four": "1\n2\n3\n4\n" }` (`maxStringLength: 12, maxArrayElements: 3`); **step 0 (`read` `maxStringLength` with aliased fd `4<&3`):** `exec 3</lines; exec 4<&3; read -u 3 v; read -u 4 v` -> `exit 126`, `limitName: "maxStringLength"`, `stderr` starts with `bash: read:`, `res.env.v === "ok"` (and native/caps test verifies fd `3` & `4` stayed at offset `3`!); **step 1 (`read -a` `maxArrayElements`):** `read -a a <<< '1 2 3 4'` -> `exit 126`, `limitName: "maxArrayElements"`; **step 2 (`mapfile` `maxStringLength`):** `mapfile a </lines` -> `exit 126`, `limitName: "maxStringLength"`, `stderr` starts with `bash: mapfile:`; **step 3 (`mapfile` `maxArrayElements`):** `mapfile a </four` -> `exit 126`, `limitName: "maxArrayElements"`, `stderr` starts with `bash: mapfile:`; **step 4 (`mapfile -O` merged sparse cap & rollback):** `a=([0]=p [1]=q); mapfile -t -O 2 a <<< $'r\ns\n'` -> `exit 126`, `limitName: "maxArrayElements"`, `a` unchanged; **step 5 (`maxLiveBytes` exhaustion during transactional `mapfile -O` / `source`):** tight `maxLiveBytes` with pre-populated `a=([0]=keep0 [5]=keep5)` and open `exec 3</big; exec 4<&3; mapfile -t -O 10 -u 3 a` (and `source /big`) -> `exit 126`, `limitName: "maxLiveBytes"`, `a` and shared fd `3`/`4` offset unchanged!
52. `l6a/div-subscript-above-max-safe-int` (`S-L6a-5`, `L6a-1`): **step 0 (declaration subscript bound; `9007199254740991` is the last valid index):** `a=(x); declare a[9007199254740991]=edge; echo "max:$?:${#a[@]}"; declare a[9007199254740992]=over; echo "over:$?:${#a[@]}:${a[9007199254740991]}"; typeset a[9223372036854775807]=imax ok=1; echo "imax:$?:${#a[@]}:$ok"` -> stdout `max:0:2\nover:1:2:edge\nimax:1:2:1\n`, stderr `bash: line 1: a[9007199254740992]: bad array subscript\nbash: line 1: a[9223372036854775807]: bad array subscript\n`, exit `0` (`3.6.0` accepts both subscripts with status `0` and stores `over` at index `9007199254740991`).
53. `l6a/div-nameref-readonly-read-mapfile` (`P-L6a-6`, `L6a-4`; split from Case `44`): **step 0 (readonly referent fatal in `read`/`mapfile`):** subshell-isolated fatal checks `(readonly R=keep; declare -n nr=R; read nr <<< hack; echo no); echo rd:$?`, `(readonly -a RA=(keep); declare -n nr=RA; read -a nr <<< hack; echo no); echo ra:$?`, `(readonly -a RA=(keep); declare -n nr=RA; mapfile nr <<< hack; echo no); echo mf:$?`, plus valid `dest=old; declare -n nr=dest; read nr <<< new; echo "dest=$dest"`; **step 1 (nameref cycles):** `declare -n c1=c2 c2=c1; read c1 <<< x; echo r:$?; mapfile c1 <<< x; echo m:$?`; **step 2 (empty nameref):** `declare -n e=""; read e <<< x; echo r:$?; mapfile e <<< x; echo m:$?`.
54. `l6a/div-fdentry-read-permissions` (`P-L6a-9`, `L6a-4`; split from Case `46`): **step 0 (`FdEntry`-derived permissions & GNU independent offsets):** `printf 'from1\n' >/f; { read -u 1 x; echo "r1:$?:[$x]" >&2; } 1</f; (exec 0<&-; read x; echo "c0:$?"; read -u 0 y; echo "u0:$?"; mapfile m; echo "m0:$?"); printf 'a\nb\n' >/two; exec 3</two; exec 4</two; read -u 3 p; read -u 4 q; echo "indep:$p|$q"`.
55. `l6a/div-utf8-read-char-count` (`P-L6a-10`, `L6a-4`; split from Case `47`): **step 0 (UTF-8 character count across pipe/herestring/fd):** `printf 'éx\n' | { read -N 1 a; read -r b; echo "pipe:[$a][$b]"; }; read -rn 1 c <<< 'éx'; echo "hs:[$c]"; printf '😀z\n' >/u; exec 3</u; read -N 1 -u 3 d; read -r -u 3 e; echo "astral:[$d][$e]"; exec 3<&-`.
56. `l6a/div-read-scalar-array-target` (`P-L6a-12`, `L6a-4`): **step 0 (scalar `read` destination naming an existing array writes key/index `0`):** `declare -A m=([k]=keep); read m <<< x; echo "[$m|${m[0]-u}|${m[k]}|${#m[@]}]"; read v m <<< 'p q'; echo "[$v|${m[0]}|${#m[@]}]"; a=(1 2 3); read a <<< y; echo "[$a|${a[0]}|${a[1]}|${#a[@]}]"` -> stdout `[x|x|keep|2]\n[p|q|2]\n[y|y|2|3]\n`, exit `0` (`3.6.0` prints `[x|u|keep|1]`, `[p||1]`, `[y|1|2|3]`: it stores a hidden scalar and leaves the array untouched).
57. `l6a/div-unset-cross-frame-retire` (`P-L6a-13`, `L6a-2`): **step 0 (a write after the cross-frame retire and a second `unset` both survive the declaring function's return, for a scalar and for an array):** `x=G; w(){ unset x; x=W; }; f(){ local x=L; w; echo "in:$x"; }; f; echo "out:$x"; y=G; u(){ unset y; unset y; }; h(){ local y=L; u; echo "in:[${y-u}]"; }; h; echo "out:[${y-u}]"; a=(g1 g2); wa(){ unset a; a=(w1); }; fa(){ local -a a=(l1); wa; echo "in:${a[*]}"; }; fa; echo "out:${a[*]}"` -> stdout `in:W\nout:W\nin:[u]\nout:[u]\nin:w1\nout:w1\n`, empty stderr, exit `0` (`3.6.0` prints `out:G`, `out:[G]`, and `out:g1 g2` on the three `out:` lines: it restores the pre-`local` scalar or array when the declaring function returns; its three `in:` lines are identical); **step 1 (a write after peeling a prefix temp-env binding and a second `unset` both survive the prefixed call's return, whether the variable was previously set or unset):** `x=global; f(){ unset x; x=w; }; x=temp f; echo "out:$x"; y=global; g(){ unset y; unset y; }; y=temp g; echo "out:[${y-u}]"; unset z; h(){ unset z; z=w; }; z=temp h; echo "out:[${z-u}]"` -> stdout `out:w\nout:[u]\nout:[w]\n`, empty stderr, exit `0` (`3.6.0` prints `out:global\nout:[global]\nout:[u]\n`: it restores the pre-call binding — or unsets `z` again — when the prefixed call returns).

### 6.5 Complete §5 Row → §6 Case#Step Coverage Matrix

| Section | Option rows → `Case#Step` | Error rows → `Case#Step` |
|---|---|---|
| **§5.1 `declare`/`typeset`** | 0-arg `1#0`; `-p` 0-arg `1#1`, `2#1`–`2#6`; `-p <names>` `1#2`, `2#7`, `5#3`; `-a` `2#0`, `16#0`; `+a` `3#0`; `-A` `2#0`, `5#4`; `-i`/`+i` `3#1`; `-l`/`-u` `3#2`; `-r`/`+r` `2#4`, `3#5`; `-x`/`+x` `2#3`, `3#3`; `-n`/`+n` `3#4`, `5#2`; `-g` `4#0`, `43#0`; `-f`/`+f` `4#1`, `4#2`; `-F`/`+F` `4#3`, `4#4`; `--` `3#6`, `5#1` | `-X` `5#0`; `+X` `5#0`; bad ident `3#6`, `5#1`; bad `-n` `5#2`; cyclic `-n` `44#1`; `-p` missing `5#3`; `-f`/`-F` missing `4#2`, `4#4`; idx->assoc `5#4`; assoc->idx `5#5`; readonly `5#6`, `44#0`; sub `> MAX_SAFE_INT` `52#0`; negative sub ignored `16#0`, `16#1`; `maxStringLength` `48#1`; `maxArrayElements` `48#2` |
| **§5.2 `local`** | 0-arg/`-p` `6#0`; `-p <ops>` `6#0`; `-a` `6#1`; `-n` `6#1`, `7#3`; ignored flags/`--` `6#1` | outside fn `7#0`, `7#1`, `46#0`; bad ident `7#2`; bad `-n` `7#3`; readonly `7#4`; `maxStringLength`/`maxArrayElements` `48#1`, `48#2` |
| **§5.3 `readonly`** | 0-arg/`-p` `8#0`; `-p <ops>` `8#1`; `-a`/`-A` `8#0`; `--`/ignored `-X` `8#0`; operands `8#0`, `9#0`–`9#4` | readonly reassign `9#0`–`9#4`, `44#0`; non-ident parity `9#5`; `maxStringLength`/`maxArrayElements` `48#1`, `48#2` |
| **§5.4 `export`** | 0-arg/`-p` `10#0`; `-p <ops>` `10#1`; `-n` `10#0`, `11#2`; `--` `11#1`; operands & array `10#0`, `10#2` | bad ident (normal & POSIX fatal) `11#0`, `11#1`, `11#5`; `-n` bad ident stop `11#2`; readonly `11#3`, `44#0`; `maxStringLength` `48#0` |
| **§5.5 `unset`** | var-first `12#0`, `13#0`–`13#3`, `14#0`, `40#0`; `-v` `12#1`, `14#1`; `-f` `12#1`; `-n`/`-nv`/`-vn` `42#0`, `42#1`; cross-frame retire / temp-env peel `57#0`, `57#1`; `--` `15#0` | bad ident/`--` `15#0`; `-vf`/`-nf` `42#2`; readonly `15#1`, `42#1`; scalar sub `15#2`; quoted idx sub `15#3`; bad neg sub `15#4`, `47#0`; sub `> MAX_SAFE_INT` `47#1` |
| **§5.6 `eval`** | blank `17#0`; `--` & `-` `17#1`; stdin sharing `32#1`, `32#2` | `-x` `17#2`; parse err `18#0`; lexer err `18#1`; `maxSourceDepth` `50#0`; `maxStringLength`/`maxSourceBytes` `49#0`, `49#1` |
| **§5.7 `source`/`.`** | `--` `19#0`, `20#0`; `-x` filename `20#1`; caller positionals `19#1`; extra args `19#2` | missing arg `20#0`; missing/dir/`NotDir` `20#2`; VFS symlink loop and host-mount read failures: Gate 4 (`test/l6a-security.test.mjs`); parse err `20#3`; `maxSourceDepth` `50#0`; `maxStringLength`/`maxSourceBytes`/`maxLiveBytes` `49#2`, `49#3`, `51#5` |
| **§5.8 `exec` & scripts** | redir-only/`exec --` `21#0`, `21#1`; `exec [--] cmd` `39#0`–`39#6`; `-c/-l/-a` parity `21#3` | redir err `21#2`; `127` missing `21#4`, `39#4`, `39#5`; slashed missing `27#4`, `39#4`; `126` perm/dir `27#3`, `39#6`; script parse err `28#0`; `maxSourceDepth` `50#0`, `50#1`; `maxStringLength`/`maxSourceBytes` `50#2`, `50#3` |
| **§5.9 `command`** | 0-arg `22#0`; exec `22#1`, L5 `77` (from `L6a-4`); `-p` `22#2`, `45#1`; `-v` `23#0`, `45#0`, `45#1`; `-V` `23#1`, `23#2`, `45#0`; `-z` `22#1` | `-v`/empty `24#0`; `-V` not found `24#1`; exec missing `22#3` |
| **§5.10 `builtin`** | 0-arg/`--` `25#0`, `25#1`; dispatch `25#1`, `45#2`, L5 `77` (from `L6a-4`) | not a builtin/`-n` `26#0`; 12 unimplemented (incl. collision) `26#1`, `45#2` |
| **§5.11 `read`** | `REPLY` `29#0`; `-r` `29#1`, `30#0`; `-d` `30#0`, `30#1`, `31#3`; `-n` `31#0`–`31#2`, `55#0`; `-N` `31#2`, `31#3`, `55#0`; `-a` `29#4`, `29#5`, `33#1`; `-u` `32#0`, `54#0`; `-t` `33#0`, `33#1`; `-p/-s/-e/-P/-i/--/-z` `33#0`; scalar operand naming an array `56#0` | EOF `29#6`, `30#3`, `31#2`; bad ident/empty nr `34#0`, `53#2`; cyclic nr `53#1`; readonly `34#1`, `34#6`, `53#0`; bad `-n/-N/-u` `34#2`; write-only/closed fd `0` `34#3`, `54#0`; unopened `-u` `34#4`, `54#0`; neg `-t` `34#5`; `maxStringLength`/`maxArrayElements` `51#0`, `51#1` |
| **§5.12 `mapfile`** | basic `35#0`; `-t` `35#1`, `35#2`; `-d` `36#0`, `36#1`; `-n` `36#2`, `41#0`; `-O` `36#3`, `37#0`; `-s` `36#2`; `-u` `41#0`–`41#2`; `-C/-c/--/-z` `37#0` | bad ident/empty nr `38#0`, `53#2`; cyclic nr `53#1`; bad `-O` `38#1`; readonly `38#2`, `53#0`; missing `-u` arg `41#2`; bad `-u` spec `41#2`; write-only/closed `41#2`, `54#0`; unopened `-u` `41#2`, `54#0`; `maxStringLength`/`maxArrayElements` `51#2`–`51#4` |

---

## 7. Objective exit gates (`Gates 1–8`) & what blocks the merge

Every slice PR must pass `make check` and Gates 1, 2, 3, 4, 6, and 8 on its landed scope; Slice `L6a-4` must pass all **eight** gates over the entire lot before merge. **Any failure on any gate below blocks merging the PR.**

1. **Gate 1 — Repo, zero-import & scope gate (`make check`, `G1`–`G8`, `K1`, `harness check scope`).**
   - `wasm32-wasip2` release build produces zero warnings and zero imports (`S1`); `Cargo.lock` lists only `sentropic-bash-kernel`; zero `.py` files; zero attribution trailers; `git diff --stat main -- host wit tools Makefile package.json kernel/src/limits.rs` is empty (`+0 B` on all five JS budgets). **Blocks merge** on any violation.
2. **Gate 2 — Parity, divergence & coverage gate (`test/parity/l6a.test.mjs`, `test/l6a-coverage.test.mjs`).**
   - **Strict parity (`defineParityTests`):** replays `test/cases/l6a/*.case.json`: `failed === 0`, `notCovered === 0`, `passed + totalExcluded === recorded`. Before `L6a-4`, `cases` exclusions hold only `pending-l6a-N` for later L6a slices; at `L6a-4` exit, `pending-l6a* === 0` (L5 Cases `37` and `77` are both unexcluded in `L6a-4`, never earlier).
   - **Divergence accounting:** `divergences` exclusions in `exclusions.json` reference **only** registered `DIVERGENCES.md` `V` numbers (decided rows from §9). Every excluded Group D case is executed and asserted directly in `test/parity/l6a.test.mjs` (`statusProbe`, stdout, stderr, exitCode, env, fs, coverage).
   - **Coverage:** all 15 L6a `bash:builtin:<name>` identifiers are hit and match snapshot sequences 1-for-1 on strict-parity cases; all prior lot parity suites (`l1d`, `l2`, `l3`, `l4`, `l5`, `l7a`, `l8a`, `l8b`, `l10a`, `la1`) remain 100% green. **Blocks merge** on any failure or unregistered exclusion.
3. **Gate 3 — Caps, failure-site & same-fiber rollback gate (`test/l6a-caps.test.mjs` + native `*_tests.rs`).**
   - Exercises Cases `48`–`51` using **preloaded `files`/`env` and split arguments** so outer script parsing/word expansion never hits the limit first, asserting:
     1. `exitCode === 126`, `status === "limit-exceeded"`, exact `limitName`, and the **builtin-specific stderr prefix** (`bash: export:`, `bash: declare:`, `bash: eval:`, `bash: source:`, `bash: /mybin/...:`, `bash: read:`, `bash: mapfile:`), never `"bash: word expansion:"`;
     2. **Same-fiber rollback on the failing `ExecResult` itself:** earlier completed statements in the same script remain in `res.env`, while earlier operands of the failing builtin invocation (`export y=changed x+=overflow`) and destination arrays (`mapfile -O 2 a`) are rolled back cleanly in `res.env`;
     3. **FD-alias & `maxLiveBytes` rollback:** under `maxStringLength`, `maxArrayElements`, `maxWorkUnits`, and tight `memoryCeilingBytes` / `maxLiveBytes` exhaustion during `mapfile -O` and `declare a+=(...)`, both primary fd `3` and duped alias `4<&3` keep their exact pre-command byte offset and `a` keeps its pre-command elements (asserted via a `trap` / subshell probe or native `Fiber` inspection in `read_tests.rs` / `decl_tests.rs`, plus `Budget::high_water` assertions proving rejected strings were never allocated);
     4. **Proven 10,000-depth execution:** with `maxSourceDepth: 10001, maxCommandCount: 50000, maxWorkUnits: 5000000`, a recursive VFS script (and `eval` / `source` chain) incrementing `((d++))` runs to `d == 10000` and prints `reached:10000\n` (`exit 0`), and under `maxSourceDepth: 10000` exits `126` (`limitName === "maxSourceDepth"`) with `res.env.d === "10000"` — proving all 10,000 frames actually executed without hitting `maxCommandCount`, `maxWorkUnits`, or a Wasm trap! **Blocks merge** on any wrong failure site, partial mutation, offset leak, or trap.
4. **Gate 4 — Security & sandbox gate (`test/l6a-security.test.mjs`, grown per slice).**
   - `S1`/`S2`: zero host calls with zero grants across all 12 builtins and VFS scripts; ungranted host mounts fail closed with 0 `HostReq`s; `builtin` with colliding VFS `/mybin/echo` or `/usr/bin/caller` or custom command `caller` never executes external/custom targets (`P-L6a-7`).
   - Host-mount TOCTOU safety (§4.3 item 1): custom `userFs` mock whose `stat().size` reports `10` B while `readFileBuffer()` returns `100` KB under `maxStringLength: 64` fails with `exit 126` (`maxStringLength`), transferring `<= 65` B into `live`.
   - Host-mount `read` / `mapfile` suspension (§4.3 item 6, lands in `L6a-4`): on a granted host mount, `exec 3<>/mnt/f; read -u 3 a; read -u 3 b` and `exec 3<>/mnt/f; mapfile -t -u 3 arr` return the same values as on a VFS file, and every host read is asked for at most `HOST_READ` bytes; a `userFs` mock that serves `100` KB without a newline under `maxStringLength: 64` fails with `exit 126` (`maxStringLength`, stderr prefix `bash: read:`), transfers at most one `HOST_READ` chunk, and sets no destination variable; a mock whose read rejects yields `bash: read: read error: 3: Bad file descriptor\n` (and `bash: mapfile: read error: 3: Bad file descriptor\n`) with status `1`.
   - `source` read failures that no §6 step can build (`ln` is Lot L9b): **VFS symlink loop** — after `await bash.fs.symlink("loop", "/w/loop")`, `source /w/loop; echo $?` prints `1\n` on stdout and `bash: /w/loop: No such file or directory\n` on stderr (the `3.6.0` oracle output), emits zero `HostReq`, and stops the hop walk at `MAX_SYMLINK_DEPTH = 40`; **host-mount read failures** — on a granted host mount, a `userFs` mock whose `stat` or `readFileBuffer` rejects with an `EACCES` error, with an `ELOOP` error, and with an `EIO` error makes `source /mnt/f; echo $?` print `1\n` on stdout and `bash: /mnt/f: No such file or directory\n` on stderr in all three runs (the single read-failure text of §5.7.2). These assertions land with `source` in `L6a-3`.
   - Shebang non-consultation: `#!/usr/bin/python3`, `#!/nonexistent/interp -x`, and `#!` without `\n` execute in-kernel with zero VFS/host lookup of the interpreter path.
   - `S10`: `__proto__`, `constructor`, `prototype`, `toString`, `valueOf` across all 12 builtins preserve `Object.getPrototypeOf(res.env) === null`. `S11`: `read -t` emits zero `Clock`/`Sleep` calls. **Blocks merge** on any failure.
5. **Gate 5 — Performance gate (`test/l6a-perf.test.mjs`, `L6a-4`; Room 1 records oracle baselines).**
   - Release Wasm, 3 warm-up runs, median of 5 runs (Room 2 never invokes `just-bash`, §1; Room 1 records `just-bash@3.6.0` reference medians on the same machine during snapshot handoff for PR comparison):
     - `1 000` iterations of `f(){ local x=1; unset x; }; f`: **`<= 20 ms`**;
     - `500` iterations of `export x=val; declare -p x >/dev/null`: **`<= 20 ms`**;
     - `1 000` iterations of `command -v echo >/dev/null; builtin true`: **`<= 20 ms`**;
     - `while IFS=: read -r a b c; do :; done` over `2 000` lines (~60 KB VFS file): **`<= 30 ms`**;
     - `mapfile -t arr` over `10 000` lines (~200 KB VFS file) + `echo ${#arr[@]}`: **`<= 25 ms`**;
     - `200` invocations of an executable VFS script on `$PATH`: **`<= 40 ms`**;
     - EVOL `M3` (1 000-iteration `echo` loop): no regression vs `main` exceeding both `max(10%, 0.5 ms)` and baseline p95 spread (Annex H).
   - **Blocks merge** if any ceiling is exceeded or `M3` regresses (Room 2 never raises a ceiling).
6. **Gate 6 — Native Rust unit gate (`cargo test --lib`, with and without `test-commands`).**
   - At least **95** new unit tests (`>= 25` in `L6a-1`, `>= 20` in `L6a-2`, `>= 25` in `L6a-3`, `>= 25` in `L6a-4`), including direct `Fiber` assertions on `Budget::high_water`, `SavedCell` `declare -g` shadowing, linear sparse merge (`O(M + N)`), `FdEntry` offset rollback on aliased fds, and 10,000-deep `Fiber` drop safety. **Blocks merge** if below count or red.
7. **Gate 7 — Deterministic fuzz gate (`test/l6a-fuzz.test.mjs` + native, `L6a-4`).**
   - Seed `0x5345_4E54_4C36_4146`; `>= 2 500` grammar-generated and byte-mutated scripts mixing all 12 L6a builtins, nested `command`/`builtin`/`exec`, `EXIT`/`ERR` traps, nameref chains, VFS `#!` scripts, `FdTable` aliases, NUL/invalid-UTF-8 streams, and sparse origins under `maxWorkUnits: 200_000, maxCommandCount: 2_000, maxCallDepth: 40, maxSourceDepth: 20, maxLoopIterations: 1_000, maxArrayElements: 256, maxStringLength: 16_384`. Zero traps, panics, or hangs, `Object.getPrototypeOf(res.env) === null`, `bash.exec("echo ok")` succeeds afterward, wall time `< 60 000 ms`. **Blocks merge** on any violation.
8. **Gate 8 — Cold-start (`M1 <= 25.0 ms`), cumulative budget & size gate (`node tools/measure-l2.mjs`).**
   - At least **3 back-to-back alternated Annex H pairs** (`main` then slice, load-average delta `<= 0.5` per pair or discard and rerun):
     - Median of pair medians: **`M1 <= 25.0 ms`**, **`M1 <= M1_entry + cumulative_slice_share_ms`** (§8.1), **`M2 <= 0.20 ms`**, **`M3a <= 0.070 ms`**, **`M5 <= 10 000 000 B`**;
     - Core Wasm delta within slice cap (§2.4) and cumulative L6a delta **`<= +33 000 B` raw / `<= +12 000 B` gzip** (`M6-wasm <= 1 500 000 B` raw / `<= 700 000 B` gzip);
     - `run_vm` unstripped symbol size delta `<= +256 B` across L6a; all five JS budgets (`B_cold`, `Z_cold`, `B_total`, `Z_total`, `T`) **equal `main` (`+0 B`)**.
   - **Blocks merge** on any budget breach (apply §8.3 Rank 1 first; escalate to conductor/owner if still over).

---

## 8. Post-L5 `M1` cumulative budget, Liftoff isolation & deferral governance

### 8.1 Measured baseline & mandatory post-L5 entry check

| Metric | Hard budget | Measured `main` `149f45a` (post-L4-3 + `wasm-opt`, `L5.md` §8.1) | L5 cap (`L5.md` §8.2: `<= +95 KB` raw) | Required post-L5 entry gate (`M1_entry`) | L6a cumulative cap (`<= +33 KB` raw) | Remaining headroom for L6b + L9 |
|---|---:|---:|---:|---:|---:|---:|
| `B_cold` / `B_total` / `T` (B) | `58 000` / `83 000` / `113 000` | `57 943` / `82 117` / `111 223` | `+0 B` | unchanged | **`+0 B`** | `57 B` (`+0 B` in kernel lots) |
| `M6-wasm` core raw / gzip (B) | `1 500 000` / `700 000` | `838 704` / `329 487` | `<= 933 704` / `<= 364 487` | measured `M6_entry` | `<= M6_entry + 33 000` / `+ 12 000` | `> 530 KB` raw / `> 320 KB` gzip |
| `M1` cold start median (ms) | **`25.00`** | `23.95–24.10` (quiet) | `+0.19–0.55` (outlined decode) | **`M1_entry <= 24.65 ms`** | **`<= +0.20 ms` (`<= 24.85 ms`)** | **`>= 0.15 ms`** for L6b + L9 |
| `M2` / `M3a` (ms) | `0.20` / `0.070` | `~0.145` / `~0.051` | `~0.147` / `~0.051` | `<= 0.16` / `<= 0.055` | `<= 0.20` / `<= 0.070` | `>= 0.04` / `>= 0.015` |

- **Why naive `+0.86 ms / 100 KB` vs outlined `+0.20 ms / 100 KB` matters, and why we gate on measured `M1_entry`:** `GATE_L2.md` proved that un-outlined code merged into `run_vm` pays V8 Liftoff compilation on `echo hi` (`0.86+ ms / 100 KB`), whereas `#[inline(never)]` handlers preserved by `wasm-opt --no-inline=* -Oz` pay **only** V8 module validation/decode (`~0.20 ms / 100 KB`, i.e. `~0.066 ms` for `+33 KB`). However, if L5 exits near `24.9 ms`, even `+0.15–0.24 ms` would cross `25.0 ms` (`25.14 ms`) and starve L6b/L9.
- **Pre-branch hard stop:** Before `L6a-1` branches from post-L5 `main`, run 5 Annex H pairs on post-L5 `main` to record `M1_entry`. **If `M1_entry > 24.65 ms`, `L6a-1` does NOT branch**: run Rank 1 Liftoff/symbol outlining on `main` first, or escalate to the owner for structural relief (Rank 3). Across L6a, cumulative `M1` shares are `L6a-1 <= +0.05 ms`, `L6a-2 <= +0.03 ms`, `L6a-3 <= +0.06 ms`, `L6a-4 <= +0.06 ms` (`total <= +0.20 ms`).

### 8.2 Mandatory code-size & Liftoff rules (enforced in Carbon review)
1. Every L6a builtin entry point, option parser, and listing formatter carries `#[inline(never)]` outside `Fiber::run_vm` (`run_vm` unstripped symbol delta `<= +256 B`, checked via `CARGO_PROFILE_RELEASE_STRIP=false` in every PR).
2. One shared quoting module in `xform.rs` serves `@Q`/`@A`/`@K` (L4), `set` listing (L5-4), `declare`, `declare -p`, `export -p`, and `readonly -p`.
3. `decl.rs` replaces the ~185 lines of L4-1 `DeclareFlags` / `exec_assign_builtin` / `apply_declare_item` in `vm.rs`.
4. One shared `FdTable` `fd_read_slice` / `fd_commit_advance` helper serves both `read` and `mapfile`.
5. Zero `core::fmt` (`write!`, `format_args!`, `Display`) and zero generic closure monomorphization in L6a modules; assemble diagnostics via `&[&[u8]]` slices and decimal byte writers.

### 8.3 Triage & strict deferral governance
Micro-deferrals of individual builtin flags save `< 0.07 ms` combined (`~1–6 KB` of cold outlined Wasm) and **cannot** cure a structural `M1` overrun. Therefore:
1. **Rank 1 — Zero-feature-loss Liftoff & deduplication audit (autonomous in Room 2):** inspect top-20 unstripped function deltas; outline any cold path inlined into `run_vm`, `step_simple_cmd`, or `advance_slice`; unify L5-4 `set` variable listing with `decl.rs` (`3–6 KB` / `0.05–0.35 ms` when Liftoff-bound; `0` cases deferred).
2. **Rank 2 — Feature deferral (FORBIDDEN without an explicit owner decision & spec amendment):** Room 2 and the conductor MUST NOT defer any parity feature (`read -N`, `mapfile`/`readarray`, `declare -f`/`-F`, `declare -p` filters) unilaterally. Deferring any mandatory surface requires: (a) an explicit **owner decision**, (b) a registered **`DIVERGENCES.md` row**, (c) matching `test/parity/exclusions.json` entries, and (d) an **amendment to §2.1 and §6** of this spec.
3. **Rank 3 — Architectural escalation to owner (EVOL D13 Cargo `slim` split / Wasm code-section ordering):** if `M1 > 25.0 ms` persists with `run_vm` flat (`<= +256 B`), pause slice merge and present the 5-pair `Import / new / first exec` breakdown to the owner (`M1 <= 25.0 ms` is never relaxed).

---

## 9. Decisions & divergence register (05/12)

All architectural choices, `upstream-defect` divergences, and `sandbox` limit rows for Lot L6a are decided as of 05/12: final owner decisions cover `D-L6a-1`..`D-L6a-4` and cross-lot L5 bindings (§9.1), and conductor decide-and-trace resolutions under the owner's standing 05/12 policy (`just-bash` defects follow GNU Bash; sandbox limits are mandatory security requirements; features keep `just-bash` parity) cover `Q-L6a-1`..`Q-L6a-3` (§9.2) and `P-L6a-1`..`P-L6a-11` + `S-L6a-1`..`S-L6a-5` (§9.3). The conductor added `P-L6a-12` and `P-L6a-13` on 06/12 under the same standing policy (§9.3); no 05/12 decision is changed by them.

### 9.1 Binding owner decisions (05/12 — final)

| ID | Topic | `just-bash@3.6.0` behaviour (verified in Room 1) | Decided `@sentropic/bash` behaviour | `DIVERGENCES.md` |
|---|---|---|---|---|
| **`D-L6a-1`** | `exec [--] cmd` replacement & failure (`B1`, `B2`) | Pass-through stub: runs `cmd` and continues the script; `exec -- cmd` silently drops `cmd` and returns `0`. | Successful dispatch replaces current scope without firing `EXIT`/`ERR` traps; resolution failure (`127`/`126`) fires `EXIT` trap and exits scope unless `shopt -s execfail` is active at top-level (§5.8.1 Cases A & B; supersedes L5 §5.10.5). | Register next free `V#` (`upstream-defect`, Case `39`, `L6a-3`) |
| **`D-L6a-2`** | `unset X` target precedence | Without `-v`/`-f`, deletes variable `X` **and** function `X` simultaneously. | Unsets variable/array/declared-unset `X` first, leaving function `X` intact; unsets function `X` only when no variable `X` exists (§5.5.1). | Register next free `V#` (`upstream-defect`, Case `40`, `L6a-2`) |
| **`D-L6a-3`** | `mapfile` / `readarray` `-u <fd>` vs `-C`/`-c` | Skips `-u`, `-C`, `-c` with their argument, silently reading fd `0` instead of `<fd>`. | Implements `-u <fd>` on `FdTable` (matching `read -u <fd>`); keeps `-C <cb>` and `-c <q>` accepted and ignored (§5.12). | Register next free `V#` (`upstream-defect`, Case `41`, `L6a-4`) |
| **`D-L6a-4`** | `declare -f` function bodies | Prints `<name> ()\n{\n    # function body\n}\n` (0 args) and checks existence silently (`<fn...>`). | Keep strict `3.6.0` parity (no AST pretty-printer, §5.1.1). | None (strict parity, Case `4`) |
| **Cross-lot (05/12)** | `EXIT`/`ERR` traps & `>f 2>f` independent offsets | `trap` unimplemented (`127`); `>f 2>f` end-of-command flush overwrote `stdout` with `stderr`. | L5-7 lands `EXIT`/`ERR` traps; L5-3a lands GNU independent file offsets on separate opens (`>f 2>f`, `3<f 4<f`). L6a aligns trap & fd rules in §4.4 & §5.11.1. | Registered by L5 |

### 9.2 Conductor decisions on former open questions (`Q-L6a-1`..`Q-L6a-3`, 05/12)

| ID | Topic & corrected GNU comparison | Decided `@sentropic/bash` behaviour | Status |
|---|---|---|---|
| **`Q-L6a-1`** | `unset -n <nameref>`: `3.6.0` rejects `-n` (`exit 1`) and unsets the referent; GNU Bash unsets the nameref itself (failing with exit `1` if the nameref itself is `readonly`, succeeding if only the referent is `readonly`, and rejecting `-nf`/`-vf`). | Implement `unset -n` (plus `-nv`/`-vn`, rejecting `-nf`/`-vf`, §5.5.1 item 2; registered via **`P-L6a-2`** in §9.3). | decided (conductor, 05/12), rationale: just-bash 3.6.0 defect rejects `-n` and destroys the caller's referent instead of unsetting the nameref per GNU Bash |
| **`Q-L6a-2a`** | `command -v`/`-V` unslashed `$PATH` script lookup: `3.6.0` checks only registered commands when unslashed (missing executable VFS/host-mount scripts on `$PATH`), while preserving function introspection before `$PATH`. | Search `$PATH` for unslashed executable VFS/host-mount scripts in `command -v`/`-V`, preserving function introspection before `$PATH` and function bypass during execution (§5.9.1; registered via **`P-L6a-3`** in §9.3). | decided (conductor, 05/12), rationale: just-bash 3.6.0 defect omits `$PATH` scripts in `command -v`/`-V` while `command <name>` executes them; follows GNU Bash |
| **`Q-L6a-2b`** | `command -pv`/`-pV` default-path introspection: `3.6.0` honours `-p` (`/usr/bin:/bin`) during execution but ignores `-p` under `-v`/`-V`. | Honour `-p` (`/usr/bin:/bin`) during `command -pv`/`-pV` (§5.9.1; registered via **`P-L6a-4`** in §9.3). | decided (conductor, 05/12), rationale: just-bash 3.6.0 defect ignores `-p` during `-v`/`-V` introspection; follows GNU Bash so `command -pv`/`-pV` matches `command -p` |
| **`Q-L6a-3`** | `exec -c`, `-l`, `-a <name>`: `3.6.0` treats `-c`/`-l`/`-a` as command names (`exit 127`). **Corrected GNU Bash comparison:** in GNU Bash, `exec -c` clears the environment **including prefix assignments** (`FOO=1 exec -c env` passes an empty env), and `-a name` / `-l` modify OS `argv[0]` passed to `execve`, which sets `$0` for binary shells invoked without a script file, **not** a `#!` script's `$0` (which receives the script path). | Deferred at strict `3.6.0` parity: support `--` only on `exec`; defer `-c`, `-l`, `-a` (Case `21#3`; no divergence). | decided (conductor, 05/12), rationale: OS `execve` `argv[0]`/clean-env feature absent in `just-bash@3.6.0`; deferred at parity with `just-bash` under the 05/12 feature-parity rule |

### 9.3 Conductor-decided divergence & sandbox rows (05/12 decide-and-trace)

Every observable difference below between `@sentropic/bash` and `just-bash@3.6.0` (beyond the three 05/12 owner-decided rows `D-L6a-1..3` in §9.1) is decided under the owner's standing 05/12 policy (`just-bash` defects follow GNU Bash; sandbox limits are mandatory security requirements; features keep `just-bash` parity) and registered in `DIVERGENCES.md` + `test/parity/exclusions.json` using the next free `V` number before its consuming slice branches.

| ID | Kind | Slice & Case | Decided `@sentropic/bash` behaviour | Status |
|---|---|---|---|---|
| **`P-L6a-1`** | `sandbox` | `L6a-3`, Case `39` | Execute implemented shell/kernel builtins in-kernel under `exec [--] <builtin>` (unwinding without `EXIT`). | decided (conductor, 05/12), rationale: mandatory S1/S2 zero-import sandbox requirement because host `/bin` binaries (`echo`, `true`, `pwd`) do not exist |
| **`P-L6a-2`** | `upstream-defect` | `L6a-2`, Case `42` | Implement `unset -n` (`Q-L6a-1`, plus `-nv`/`-vn`, rejecting `-nf`/`-vf`) so unsetting a nameref removes the reference itself. | decided (conductor, 05/12), rationale: just-bash 3.6.0 defect rejects `-n` and destroys the caller's target variable; follows GNU Bash |
| **`P-L6a-3`** | `upstream-defect` | `L6a-3`, Case `45` | Search `$PATH` for unslashed executable VFS/host-mount scripts in `command -v`/`-V` (`Q-L6a-2a`). | decided (conductor, 05/12), rationale: just-bash 3.6.0 defect omits `$PATH` scripts in `command -v`/`-V`; follows GNU Bash so `command -v myscript` agrees with `command myscript` and `type` |
| **`P-L6a-4`** | `upstream-defect` | `L6a-3`, Case `45` | Honour `-p` (`/usr/bin:/bin`) during `command -pv`/`-pV` (`Q-L6a-2b`). | decided (conductor, 05/12), rationale: just-bash 3.6.0 defect ignores `-p` during `-v`/`-V`; follows GNU Bash so introspection reports the exact command `command -p` executes |
| **`P-L6a-5`** | `upstream-defect` | `L6a-1`, Case `43` | Make `declare -g` update the hidden global `SavedCell` when a `local` shadows `<name>`. | decided (conductor, 05/12), rationale: just-bash 3.6.0 defect mutates the local and reverts the global on return; follows GNU Bash |
| **`P-L6a-6`** | `upstream-defect` | `L6a-1`, Case `44`; `L6a-4`, Case `53` | Resolve namerefs and enforce `VarAttrs::READONLY` on the referent across `declare`, `export`, `readonly`, `read`, and `mapfile`. | decided (conductor, 05/12), rationale: just-bash 3.6.0 defect allows `declare nr=2` to overwrite a readonly referent; follows GNU Bash |
| **`P-L6a-7`** | `sandbox` | `L6a-3`, Case `45` | Prohibit external `$PATH`/VFS/custom-command fallback in `builtin <name>`. | decided (conductor, 05/12), rationale: mandatory S2/S7 sandbox isolation fixing just-bash 3.6.0 executing `/usr/bin/caller` on `builtin caller` |
| **`P-L6a-8`** | `upstream-defect` | `L6a-3`, Case `46` | Isolate child scripts (`Frame::ScriptEnd`) to exported env only, clean functions/traps/options, full `$1..$N`, comment-lexed `#!` (`$LINENO=2`), and a hard `local`/`return`/`break` barrier. | decided (conductor, 05/12), rationale: just-bash 3.6.0 defect leaks caller state/unwind frames into child scripts and misnumbers `$LINENO` after `#!`; follows GNU Bash |
| **`P-L6a-9`** | `upstream-defect` | `L6a-4`, Case `54` | Derive `read`/`mapfile` fd permissions from `FdEntry` (allowing `read -u 1` under `1<f` and reporting `Bad file descriptor` on closed fd `0`). | decided (conductor, 05/12), rationale: just-bash 3.6.0 defect checks fd numbers instead of open `FdEntry` mode; aligns with L5 `FdTable` and GNU Bash offsets |
| **`P-L6a-10`** | `upstream-defect` | `L6a-4`, Case `55` | Count UTF-8 Unicode scalars (and raw invalid bytes as `1` char) uniformly in `read -n`/`-N` across pipes, stdin, and files. | decided (conductor, 05/12), rationale: just-bash 3.6.0 defect splits multi-byte UTF-8 codepoints on pipes; follows GNU Bash character counting |
| **`P-L6a-11`** | `upstream-defect` | `L6a-2`, Case `47#0` | Resolve negative indexed subscripts in `unset 'a[-k]'` relative to `max_index + 1` (`index_from_end`). | decided (conductor, 05/12), rationale: just-bash 3.6.0 defect uses populated-count offset instead of `max_index + 1`; matches `${a[-k]}`, `a[-k]=v`, and GNU Bash |
| **`P-L6a-12`** | `upstream-defect` | `L6a-4`, Case `56` | Write a scalar `read` destination that names an existing array to key `"0"` (associative) or element `0` (indexed), as plain assignment does, never to a hidden scalar. | decided (conductor, 06/12 fix brief), rationale: just-bash 3.6.0 defect stores a hidden scalar beside the untouched array so `$m` and `${m[0]}` disagree; follows GNU Bash |
| **`P-L6a-13`** | `upstream-defect` | `L6a-2`, Case `57` | A variable-mode `unset` that retires a caller's `FuncFrame` local (`fully_unset` tombstone, §4.1 item 5) or peels a prefix temp-env `Frame::Restore` entry (removing it from `undo`, §5.5.1 item 3) retires that holder for good: the return restores nothing, so a value written to the variable after the retire/peel, or a second `unset` of it, survives that return (`57#0`, `57#1`). | decided (conductor, 06/12, final), rationale: just-bash 3.6.0 defect restores the pre-`local` scalar/array or pre-call temp-env state on return, overwriting what the script wrote or unset after the cross-frame or temp-env `unset`; follows GNU Bash |
| **`S-L6a-1`** | `sandbox` | `L6a-1`, Case `48` | Enforce pre-allocation `maxStringLength` (`exit 126`, `"maxStringLength"`) on `export +=` and declaration `+=`. | decided (conductor, 05/12), rationale: mandatory S3/S4 sandbox limit fixing just-bash 3.6.0 leaving `export +=` uncapped and mis-tagging declaration `+=` as `"output_size"` |
| **`S-L6a-2`** | `sandbox` | `L6a-4`, Case `51` | Return `Status::LimitExceeded` (`exit 126`, `"maxArrayElements"`) on `mapfile`/`readarray` element overflow before mutating `<array>`. | decided (conductor, 05/12), rationale: mandatory S3/S4 sandbox limit replacing just-bash 3.6.0 `Status::Completed` (`exit 1`) with pre-mutation `LimitExceeded` |
| **`S-L6a-3`** | `sandbox` | `L6a-3`, Case `50` | Count child VFS/host-mount scripts (`ProgKind::Script`) against `maxSourceDepth` (`exit 126`) before file read. | decided (conductor, 05/12), rationale: mandatory S3 sandbox limit replacing just-bash 3.6.0 engine-dependent JS call-stack overflow (`exit 1`) |
| **`S-L6a-4`** | `sandbox` | `L6a-3`, Cases `49`, `50` | Enforce `maxStringLength` and `maxSourceBytes` (`exit 126`) before `eval` buffer join and during streaming `source`/script reads (`S3`, `S4`). | decided (conductor, 05/12), rationale: mandatory S3/S4 sandbox byte limits preventing unbounded `eval` join allocation and host-mount TOCTOU read growth |
| **`S-L6a-5`** | `sandbox` | `L6a-1`, Case `52`; `L6a-2`, Case `47#1` | Bound positive indexed array subscripts to `0 ..= MAX_SAFE_INT` (`bad array subscript`, `exit 1`) in declaration operands and `unset`; Case `16` stays strict parity. | decided (conductor, 05/12), rationale: mandatory S3 sandbox bound preventing `u64`/`f64` precision wrap above `2^53 - 1` |

### 9.4 Verified `3.6.0` quirks reproduced as strict parity (EVOL D1)
Each quirk below was verified against `just-bash@3.6.0` in Room 1 and is reproduced without divergence:
- `declare` invalid option and invalid scalar identifier diagnostics print `bash: typeset: ...`, while `-p`, `-n`, and array conversions print `bash: declare: ...` (§5.1);
- `declare +i` is accepted without clearing `INTEGER`; `declare -p` on arrays emits `-a`/`-A` without merging `-r`/`-x`; `declare -p` with 0 operands omits declared-unset scalars, while `declare -px x y` with named operands ignores filter flags; a `declare a[-k]=v` operand with a negative subscript assigns nothing and exits `0` (§5.1);
- `local` / `local -p` with 0 operands outputs raw unquoted `name=value` lines; `local` ignores unknown `-<flag>` characters; bare `local R` without `=` on a `readonly` variable succeeds without modifying `R`, while `local R=...` is fatal (§5.2);
- `readonly` ignores unknown `-<flag>` options before `--`, accepts non-identifier keys (`readonly 1bad=x`, exit `0`), and ignores `-p` when operands are present (`readonly -p R`, §5.3);
- `export` treats `-<flag>` other than `-n`/`-p`/`--` as an invalid identifier (`exit 1`), sets `env[arr] = ""` while keeping array elements on `export arr`, and stops on the first invalid identifier under `export -n` while continuing without `-n` (and is fatal in `set -o posix`, §5.4);
- `unset` treats `--` as an invalid identifier (`exit 1`) while continuing operands, allows positional `-f` / `-v` switching, unsets literal key `@` on `unset "m['@']"` while unsetting the whole array on `unset 'm[@]'`, and treats `readonly` as **recoverable** (`exit 1`) whereas assignment builtins/`read`/`mapfile` treat `readonly` as **fatal** (§5.5);
- `source` treats leading `-<opt>` other than `--` as a literal filename, always prefixes missing-filename errors with `bash: source:` even for `.`, and reports every failed `stat` or read of the file (missing file, directory, symlink loop, host-mount permission or I/O failure) as `No such file or directory` with status `1` (§5.7);
- `command -v`/`-V` checks the 59 `bash:builtin:*` names before shell functions, ignores unknown flag characters, and omits `bash: ` on `-V` `<name>: not found` (§5.9);
- `read` silently ignores unknown option letters and missing trailing option arguments, parses `-n`/`-N`/`-u` via leading-integer `parseInt` (`"1.5" -> 1`), ignores `\` escapes under `-N` even without `-r` (unlike GNU Bash), writes string keys `'0'`, `'1'` on `read -a assoc`, and treats `-t -1` as no-timeout sentinel while other `-t < 0` return `1` (§5.11);
- `mapfile` / `readarray` clears existing elements on explicit `mapfile -O 0` (unlike GNU Bash 5.2, which preserves non-overwritten indices when `-O 0` is explicit), writes `'0'`, `'1'` on `mapfile assoc`, and omits `bash: ` on `mapfile: <name>: not a valid identifier`, `mapfile: invalid array origin`, and fatal `mapfile: <name>: readonly variable` (§5.12).
