# Lot L6a — State-coupled builtins

**Size.** 3 points, Strong (PLAN §8 L6a).
**Builder.** Sonnet 5.5; fallback Gemini 4 Argon.
**Review.** Carbon, full review of every slice PR, dispatched on a green `make check`.
**Branch.** `feat/l6a-builtins-state`, worktree `tmp/l6a-builtins-state` (landed as five PR slices `L6a-1` to `L6a-5`, each at most 1 500 changed lines with a 1 300-line target, every commit at most 150 changed lines).
**Outcome.** The twelve state-coupled builtins of PLAN §8 L6a (`declare`/`typeset`, `local`, `readonly`, `export`, `unset`, `eval`, `source`/`.`, `exec`, `command`, `builtin`, `read`, `mapfile`/`readarray`) expose their complete just-bash 3.6.0 option surface, listing formats, diagnostics and exit statuses inside the Rust/Wasm kernel, on top of the mechanisms L5 delivers (function frames and the `local` cell stack, the program stack of `eval`/`source`, the per-fiber fd table, persistent `exec` redirections, the dispatch order and the builtin id table). Every option row and every error row of §5 has an oracle case, the lot adds **0 B** of host JavaScript, and `M1` stays at or under 25.0 ms.

---

## 1. Lane rules

- **Clean-room Room 2.** Do not read, import, execute, or cite `just-bash`, `/home/antoinefa/src/bash/tmp/refs/just-bash`, or `/home/antoinefa/src/bash/tmp/bench-engines/just-bash`. Every behavioural rule, diagnostic string and limit needed is in this spec, `spec/lots/L5.md`, `spec/lots/L4.md`, `spec/SPEC_EVOL_BASH_SANDBOX.md`, `plan/PLAN_BASH_SANDBOX_V1.md`, and the committed snapshots under `test/cases/`. Behaviour marked `unverified` is "observed in reference, to confirm by snapshot": the Room-1 snapshot settles it; if a snapshot and this text disagree, the snapshot wins and the builder reports the difference to the conductor.
- **Oracle snapshots are Room 1 artifacts.** Room 1 records and commits every case of §6 (`test/cases/l6a/*.case.json` + `*.snap.json`) against `just-bash@3.6.0`, and any `DIVERGENCES.md` row and `test/parity/exclusions.json` entry the owner approves in §9, before the slice that consumes them branches. Room 2 never writes, regenerates or edits a `.snap.json`. Expected outputs written in this spec are illustrative; every case is "to record".
- **`no_std` Wasm target, zero external crates.** `kernel/` compiles to `wasm32-wasip2` with zero Wasm imports (EVOL D2) and to native `cargo test --lib`. `Cargo.lock` lists only `sentropic-bash-kernel`. No runtime npm dependency.
- **Budgeted allocation everywhere.** Allocate only through `kernel::mem::{Budget, KBox, KBytes, KChunks, KMap, KRc, KString, KVec, TryClone}` against `&Fiber.live` or `&Fiber.scratch`. No `std::collections`, infallible `Vec::push`, `.to_vec()`, `.to_owned()`, `alloc::format!` or `core::fmt` in new code. Every prospective growth (array element, listing buffer, read line, mapfile element) checks its cap **before** it mutates shell state, so a limit result leaves the shell reusable (S4).
- **Zero Rust recursion on shell nesting.** `eval`, `source`, `exec cmd`, `command cmd` and `builtin cmd` dispatch through `Vm.frames` exactly like an ordinary simple command; listings of nested values (namerefs, arrays) loop, never recurse. A Wasm `unreachable` trap on any input is an automatic S3 gate failure. Every new path that reads input (`read`, `mapfile`) suspends and resumes across `Step::OutOfFuel` and `Step::Host` (custom command stdin, host-mount `FsBatch`).
- **Never a host process (D9, S2).** `exec cmd`, `command cmd` and `builtin cmd` resolve only to kernel builtins, shell functions, kernel commands, registered custom commands and their `/bin/<n>` / `/usr/bin/<n>` stubs, and user scripts run by the kernel (§5.6 item 6), through the L5 dispatch order (`spec/lots/L5.md` §5.13). Nothing in this lot spawns, `fork`s, or asks the host for a process; no new `HostReq` kind exists.
- **Kernel-only lot, frozen WIT.** `host/**`, `wit/**` and every JS file are read-only. L6a adds **0 B** to `B_cold`, `Z_cold`, `B_total`, `Z_total` and `T`. If a slice proves a host channel necessary, it stops and asks the conductor (`BR06a-EXn`, same rule as `spec/lots/L5.md` §1).
- **Do not re-specify L5.** Frames, the cell stack (`FuncFrame`, `SavedCell`), namerefs and their 100-link cap, the program stack (`ProgEnd`), `maxSourceDepth` for `source`/`eval`/trap handlers, the fd table (`FdTable`, `FdEntry`), persistent redirections of `exec` without a command word, the dispatch order, prefix assignments before special builtins and the `bash:builtin:*` hits are L5's (`spec/lots/L5.md` §4, §5.2, §5.5, §5.9, §5.10, §5.13). This spec references them by section and adds option surfaces only. A slice that finds an L5 mechanism missing or wrong reports it to the conductor and does not patch it silently.
- **Owner decisions to honour:** EVOL D1 (just-bash 3.6.0 is the authority), D4, D9, D23 (closed divergence list), the rows `V1`–`V16` of `DIVERGENCES.md` and the rows L5 registers, the decisions of `spec/lots/L5.md` §9, and the §9 decisions of this spec once taken.
- **No `/tmp` host writes, no Python, no attribution trailers.** JS test temp files live under repo-local `tmp/`. Commit with `.githooks` active (`git config core.hooksPath .githooks`).

---

## 2. Scope & PR-sized slice plan

L6a is 3 points, under the 8-point single-PR threshold, but the option surfaces of twelve builtins and their tests exceed one 1 500-line PR (L4 and L5 overran single-slice targets). L6a therefore plans **five** slices, each with a **1 300-line target and a 1 500-line hard cap**, tests included. A slice that would pass the cap splits before review, never after. Each slice keeps `make check` green, records its size and `M1` numbers (§8.3), and is reviewed by Carbon.

**Order and independence.** L6a-1 lands first: it carries the option parser and the formatter every other slice uses, and `declare -p`, which most cases use to show state. L6a-2, L6a-3 and L6a-4 then branch from `main` after L6a-1, are mutually independent (each touches its own new module and flips only its own entries of the L5 builtin id table; a conflict on the id table is a one-line rebase) and can merge in any order. L6a-5 closes the lot and branches after the other three have merged.

**Slice exit rule.** A slice exits when every §6 case whose required features (§6.0 table) have all landed passes, and every other case is excluded in `test/parity/exclusions.json` as `pending-l6a-N` (another L6a slice not yet merged) or `pending-<lot>`. Each slice ships the caps and security tests of the limits it introduces (§7 gate 4). No test shim command is added for a missing command (conductor decision, as in L5).

**Entry prerequisite (all slices).** L5 (`L5-1` to `L5-6`) is merged, including the handoff of `spec/lots/L5.md` §8.4 item 4 (cell stack `declare_local`/`restore_frame`, nameref resolver, fd-table API `fd_dup`/`fd_close`/`fd_read`/`fd_write`/`alloc_fd_var`, program stack, builtin id table). The `l6a` group of each slice is recorded and committed by Room 1.

**Entry condition on the L5 handoff (stop-and-ask).** Before L6a-1 branches, the conductor copies into the L6a lane report the exact signatures that the L5 lane report publishes for `fd_read`, `fd_dup`, `fd_close`, the cell-stack calls, the nameref resolver, the program stack and the builtin id table. §4.1 and §4.5 then bind to those signatures; the names this spec uses (`ReadWant`, `ReadPoll`, `declare_local`, ...) are **provisional** until that copy exists. If an L5 call that L6a needs is missing, or `fd_read` cannot consume up to a delimiter while advancing the shared offset (§4.5), the slice stops and asks the conductor; it does not add the call to an L5 module on its own.

**What L5 leaves to L6a** (`spec/lots/L5.md` §2 "Out of scope", §5.2 item 7, §5.5 item 5, §5.10.5, §5.13 item 3): `declare -p/-f/-F/-g` and the listing formats, `local -p`, `export -p/-n/-f`, `readonly -p/-f`, `unset` and its cell-stack interplay, `unset -n`, `exec cmd args`, `command`, `builtin`, `read`, `mapfile`/`readarray`, and the remaining `eval`/`source` option rows (§5.9 of this spec). The L5 cases `l5/redir-loop-stdin-ownership` (37) and `l5/dispatch-command-builtin` (77) are `pending-l6a` and leave the exclusion list in L6a-4 and L6a-5.

### Slice L6a-1 (target `<= 1 300` lines) — Option parser, formatter, `declare`/`typeset`
1. Shared option parser and value formatter of §4.2 and §4.3 (one module, `declare.rs`), replacing `DeclareFlags` and the silent-ignore path of `apply_declare_item` on `main`.
2. `declare`/`typeset` complete surface (§5.1) and its error rows (§5.1.6); the array index rule (§5.12.1) for `declare` subscripts.
3. Tests: `>= 25` native unit tests; caps tests for `declare` listings over `maxOutputSize`, array literals over `maxArrayElements` and huge sparse indices.

### Slice L6a-2 (target `<= 900` lines) — `local`, `readonly`, `export` surfaces and listings
1. `local` option handling and listings (§5.2 items 2–6), `readonly` (§5.3), `export` (§5.4), each through the L6a-1 parser and formatter, with their error rows.
2. Tests: `>= 15` native unit tests; caps tests for the `readonly`/`export`/`local` listings and for `export name+=value` past `maxStringLength` (§9 S-E1).

### Slice L6a-3 (target `<= 1 300` lines) — `unset`, `exec cmd`, `command`, `builtin`
1. `unset` with `-v`, `-f`, the `-n` diagnostic, array elements and the cell-stack interplay of `spec/lots/L5.md` §5.2 item 7 (§5.5).
2. `exec` with a command word (§5.6), user-script execution on the L5-5 program stack (§5.6 item 6, conductor decision), `command` with `-p`, `-v`, `-V` (§5.7), `builtin` (§5.8), flipping their entries in the L5 builtin id table.
3. Tests: `>= 25` native unit tests; security tests proving zero host process requests (§7 gate 6).

### Slice L6a-4 (target `<= 1 300` lines) — `read` and `mapfile`/`readarray`
1. `read` with every option of §5.10, `IFS` field splitting, backslash processing, fd sources through the L5 fd table.
2. `mapfile`/`readarray` with every option of §5.11.
3. Tests: `>= 25` native unit tests; caps tests for input over `maxInputBytes`, a line over `maxStringLength`, elements over `maxArrayElements` (§5.12) and `mapfile -O` at a huge origin (§5.12.1).

### Slice L6a-5 (target `<= 800` lines, estimated about 650) — `eval`/`source` option rows, cross-slice gates
1. The `eval` and `source` option and error rows L5 does not own (§5.9).
2. Cross-slice suites: coverage audit (gate 3), D4 re-entrancy additions (gate 5), security completion (gate 6), performance (gate 7), seeded fuzz (gate 9) over all §6 cases.
3. Tests: `>= 10` native unit tests. Load re-checked after the split: the kernel part is a few `source`/`eval` arms (under 100 lines); the rest is the five cross-slice suites (about 450 lines) and their native tests (about 100 lines), so the 800-line target holds.

### Out of scope for L6a
- The L5 mechanisms listed in §1 "Do not re-specify L5".
- `printf -v` (L9b), `test`/`[` beyond `main`, `getopts`, `let`, `shift`, `type`, `hash`, `help`, `caller`, `alias`/`unalias` and alias expansion, `compgen`/`complete`/`compopt` (L6b-1, L6b-2). `type` and `command -V` share one describer (§4.4) that L6a-3 lands and L6b-2 reuses.
- `bash`/`sh -c`, `xargs`, `find -exec`, `timeout`, `time` (L9a-2).
- Any host JavaScript change, WIT change, or new host request kind.

---

## 3. Allowed paths, read-only paths, divergences & merge order

### 3.1 Allowed paths (create or modify)
- New modules under `kernel/src/fiber/`: `declare.rs` (option parser, attribute changes, value formatter, `declare` listings in L6a-1; `local`, `readonly`, `export` arms in L6a-2), `unset.rs` (L6a-3), `describe.rs` (the `command -v`/`-V` describer shared later with `type`; L6a-3), `readin.rs` (`read`, `mapfile`, the line reader; L6a-4), and their `*_tests.rs`.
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
- **Prerequisites:** L5 merged (all six slices) with its `DIVERGENCES.md` rows registered; L4 (`ArrayStore`, `VarAttrs`, `split.rs`, `apply_var_attrs`), L1d (`hit_coverage`), L7a/L7b (VFS, host-mount `FsBatch` for `source` and `read -u` on file fds), L2 (path table and registered-command stubs); the user-script path of L2 §7.3 item 7 is owned by L6a-3 (conductor decision, §5.6 item 6).
- **Room 1 before each slice:** the slice's §6 group is recorded and committed, and the §9 rows it depends on are registered with their `exclusions.json` entries.

### 3.4 Divergences
- Existing rows `V1`–`V16` and the rows L5 registers stay as they are.
- New rows take **the next free `V` number at registration** (`V17` or later, after the L5 rows), never a number fixed in advance; `DIVERGENCES.md` is outside this spec branch, so each row is a conductor follow-up landed before the slice named in brackets branches. Rows proposed by this spec (labelled here, final only after §9; rows 4 and 5 are `sandbox` rows the owner confirms under D23):
  1. `upstream-defect` — `unset NAME` without `-f` removes the variable only, and removes a function `NAME` only when no variable `NAME` exists, as GNU bash does (§5.5 item 6; Q-U1; case 61) [L6a-3]. Dropped if the owner keeps parity.
  2. `upstream-defect` — `exec cmd args` ends the current shell (script, subshell, pipeline stage, `$(...)`) with the status of `cmd` once it returns, like `exit <status>` except that the `EXIT` trap does **not** run (in GNU bash the process image is replaced, so no trap fires); no host process is involved (§5.6 item 3; Q-X1; case 62) [L6a-3]. Dropped if the owner keeps parity.
  3. `upstream-defect` — `mapfile -u FD` reads from fd `FD` of the L5 fd table instead of stdin (§5.11 item 4; Q-M1; case 63) [L6a-4]. Dropped if the owner keeps parity.
  4. `sandbox` (confirm-only, §9 S-A1) — `mapfile` over `maxArrayElements` ends with the L4 limit result instead of the reference's recoverable status 1 (§5.11 item 6; case 53) [L6a-4].
  5. `sandbox` (confirm-only, §9 S-E1) — `export name+=value` checks `maxStringLength` before growing, like the other declaration builtins (§5.4 item 7; caps test only, no oracle case) [L6a-2].
- `declare -f NAME` keeps the reference output (no function body is printed) unless the owner answers Q-F1 otherwise; that answer would add a sixth row.
- Any other difference from a recorded snapshot is a defect of L6a, not a divergence (EVOL D23).

---

## 4. Exact interfaces

Struct and field names are normative for the semantics they carry; a builder may rename a private field if the review note says so. Constructing a `Fiber` or a `Shell` allocates nothing new (`M1`, `M2`).

### 4.1 Consumed APIs (on `main` after L5)
```rust
// L5 (spec/lots/L5.md §4.2–§4.4, §8.4 item 4)
fn declare_local(&mut self, name: &[u8]) -> Result<(), Fail>;   // shadow in the innermost FuncFrame
fn restore_frame(&mut self, frame: &mut FuncFrame);              // pop path, never fails on budget
fn resolve_nameref(&self, name: &[u8]) -> Resolved;              // explicit loop, NAMEREF_MAX_CHAIN = 100
fn fd_dup(&mut self, to: u32, from: u32) -> Result<(), Fail>;
fn fd_close(&mut self, fd: u32);
fn fd_read(&mut self, fd: u32, want: ReadWant) -> Result<ReadPoll, Fail>; // L6a-4 consumer
fn fd_write(&mut self, fd: u32, bytes: &[u8]) -> Result<(), Fail>;
// L5 program stack: push ProgEnd(Eval | Source), runtime parse, maxSourceDepth (§4.3, §5.9).
// L5 builtin id table: one u8 per builtin name, group, owning lot (§5.13 item 3, §8.2 rule 3).
// L4: ArrayStore { arrays, attrs }, VarAttrs (6 of 8 bits used), apply_var_attrs, syntax::identifier,
//     split.rs (IFS), expand::number. L1d: hit_coverage. limits: I_ARRAY_ELEMENTS, I_STRING_LENGTH,
//     I_INPUT_BYTES, I_OUTPUT_SIZE, I_COMMAND_COUNT, I_WORK_UNITS, I_LIVE_BYTES.
```
**Provisional.** The names above are the L5 spec names; the binding signatures are the ones the L5 lane report publishes (§8.4 item 4), copied into the L6a lane report before L6a-1 branches (§2 "Entry condition on the L5 handoff"). `ReadWant` and `ReadPoll` are placeholders: if L5 exposes only a byte-level `fd_read`, L6a-4 defines them in `readin.rs` on top of it; if no L5 call can read up to a delimiter while advancing the shared offset, the slice stops and asks the conductor.

### 4.2 Table-driven option parsing (`declare.rs`, shared by every L6a builtin)
The twelve builtins parse options in six different ways in the reference (§5). One parser driven by static tables keeps that code emitted once:
```rust
#[derive(Clone, Copy)] enum OptArg { None, Value }            // `-d D`, `-n N`, `-u FD`, ...
#[derive(Clone, Copy)] struct OptSpec { letter: u8, arg: OptArg, bit: u16 }
#[derive(Clone, Copy)] enum Scan  { Leading, Anywhere, ExactWords, Modal }  // where options are recognised
#[derive(Clone, Copy)] enum Unknown { Invalid2, Skip, Operand, NotIdentifier } // policy for an unknown letter
struct OptPolicy { specs: &'static [OptSpec], plus: &'static [OptSpec], scan: Scan, bundle: bool,
                   dashdash: bool /* `--` ends options */, unknown: Unknown, err_name: &'static [u8] }
struct Parsed { set: u16, clear: u16, values: [Option<KBytes>; 4], operands: KVec<usize> /* arg indices */ }
fn parse_opts(&mut self, policy: &OptPolicy, args: &[KBytes]) -> Result<Result<Parsed, i32>, Fail>;
```
- `Scan::Leading`: options until the first operand or `--` (`command`, `builtin`, `eval`, `source`). `Scan::Anywhere`: every argument that looks like an option is one, wherever it stands (`declare`/`typeset`, `read`). `Scan::ExactWords`: only whole words from the table, at any position (`export`, `mapfile`, `readonly`). `Scan::Modal`: whole words switch a mode for the following operands (`unset -v`/`-f`).
- A `Value` letter takes the rest of its word when anything follows it, else the next word (`-n3`, `-n 3`, `-d ''`); with `bundle: false` only the exact word form is accepted.
- `Err(status)` means the builtin has already printed its diagnostic and must stop with that status before any state change.
- The tables are `static` data; per-builtin code only interprets `Parsed`.

### 4.3 Attributes and the value formatter (`declare.rs`)
```rust
impl VarAttrs { pub const DECLARED: u8 = 1 << 6; }  // declared without a value (`declare x`, `local x`)
fn attr_letters(attrs: VarAttrs, out: &mut KBytes) -> Result<(), Fail>; // `--` or `-` + letters in order i l n r u x
fn quote_double(v: &[u8], out: &mut KBytes) -> Result<(), Fail>;     // "..." escaping \ " $ ` ; $'...' on control bytes
fn quote_safe(v: &[u8], out: &mut KBytes) -> Result<(), Fail>;       // bare | '' | '...' | $'...' (§5.1.3 item 7)
fn quote_key(k: &[u8], out: &mut KBytes) -> Result<(), Fail>;        // '...' with '\'' for an embedded quote
fn quote_min(v: &[u8], out: &mut KBytes) -> Result<(), Fail>;        // "..." escaping \ and " only (readonly listing)
```
- `DECLARED` takes one of the two free `VarAttrs` bits; the other stays free. A name with `DECLARED` and no binding reads as unset everywhere (expansion, `-v`, `${x-...}`), prints as `declare -- x` under `declare -p x`, and is skipped by every listing.
- Listings build into one `KBytes` charged to `scratch`, check `maxOutputSize` before each write (existing `out_len_ok`), and are written once; a listing over the cap ends with the `maxOutputSize` limit result, and whether the bytes before the cap are written follows the snapshot of case 23 (§5.12).
- Sorting is by byte order of the name (the reference sorts by UTF-16 code unit, equal to byte order for ASCII names; names are identifiers, so always ASCII). Associative keys sort by byte order too; a non-ASCII key order is a Group A case to record.
- All formatters are `#[inline(never)]`, take `&mut KBytes`, and use no `core::fmt`.

### 4.4 Describer and dispatch wrappers (`describe.rs`, `vm.rs`)
```rust
enum Desc { Alias(KBytes), Keyword, Builtin, Function, Path(KBytes), Command(KBytes), NotFound }
fn describe(&mut self, name: &[u8], std_path: bool, search: &mut PathSearch) -> Result<DescPoll, Fail>;
enum DescPoll { Ready(Desc), Suspend(KBytes) }   // host-mount stat of a PATH candidate, resumed like find_command
enum Bypass { None, Functions, FunctionsStdPath } // `command` = Functions, `command -p` = FunctionsStdPath
```
- `describe` follows the reference order of §5.7 item 3; it reuses `find_command`'s `PathSearch` so a PATH walk over a host mount suspends and resumes. The alias arm returns nothing until L6b-1 lands its alias table.
- `exec cmd`, `command cmd` and `builtin cmd` re-enter the L5 simple-command dispatch at the builtin step with the remaining words, a `Bypass` value, and the current redirection scope; no new frame kind is needed (the arguments are already expanded, so the re-dispatch is a loop iteration, never Rust recursion).

### 4.5 Line reader (`readin.rs`)
```rust
enum Delim { Byte(u8), Seq(KBytes), Never }  // `read -d`: first byte (Never for a multi-byte D); `mapfile -d`: whole string
struct ReadSpec { delim: Delim, max: Option<u64>, exact: bool, raw: bool, fd: u32 } // Byte(0) for `-d ''`
enum LinePoll { Line { bytes: KBytes, hit_delim: bool }, Eof(KBytes), Suspend }
fn read_line(&mut self, spec: &ReadSpec) -> Result<LinePoll, Fail>;
```
- Reads through the L5 fd table (`fd_read`) from fd `spec.fd` (0 unless `-u`), consumes exactly through the delimiter (or `max` units), and advances the shared offset of that entry, so the next `read` or command continues after it (`spec/lots/L5.md` §4.4, §5.10.5). Units are bytes (§5.10.4).
- Backslash handling without `-r` happens while scanning, so a continuation consumes the next line (§5.10.3).
- The accumulated line is checked against `maxStringLength` before each growth step, and charged to `live`; the input itself is already bounded by `maxInputBytes` where it entered the shell.
- `mapfile` calls `read_line` in a loop with work charging per line (§5.11).

### 4.6 `Fail` variants and result mapping (`kernel/src/fiber.rs`)
1. **Limit results (exit 126):** `StringLengthIn(&'static [u8])` for `read`/`mapfile` lines (§5.12 texts, `limit_name "maxStringLength"`); the existing `Elements` (`bash: array element limit exceeded (N)`, also for `mapfile`, §5.11 item 6), `Output`, `Work`, `CommandCount`, `Mem`.
2. **Script-fatal (`Status::Completed`, exit 1):** the existing `Readonly(name)` (`bash: NAME: readonly variable`) plus `ReadonlyIn { cmd: &'static [u8], name: KBytes }` for the `mapfile: NAME: readonly variable` form (§5.11).
3. Recoverable errors are plain `command_error` calls (status set, message written, execution continues); they are never `Fail`s.

---

## 5. Complete behavioural specification

Every row describes just-bash 3.6.0 as read for this spec and is confirmed only once its §6 case is recorded. The **Basis** column says why the row is believed: `ref-test` means a test of the reference asserts the behaviour; `unverified` means it was read from the reference's code only (observed in reference, to confirm by snapshot). Items marked *(quirk)* differ from GNU bash 5 and are reproduced unless §9 says otherwise. All diagnostics end with `\n`. "Fatal" means the error ends the current shell (script, subshell, pipeline stage, `$(...)`; `eval` and `source` contain it as `spec/lots/L5.md` §5.8.6 says) with the status shown.

### 5.1 `declare` / `typeset` (L6a-1)

#### 5.1.1 Options
One handler serves both names. Parsing is `Scan::Anywhere` with bundling (`-ix`): **every** argument starting with `-` or `+` and containing no `=` is an option group, wherever it stands, so `declare x=1 -r` makes `x` readonly *(quirk, unverified)*. `--` ends option parsing. An invalid letter stops the builtin before any change.

| Option | Effect | Basis |
|---|---|---|
| `-a` | indexed array | ref-test |
| `-A` | associative array | ref-test |
| `-a -A` together | no error; `-A` wins | unverified |
| `-i` | integer: each assigned value is evaluated as arithmetic; an arithmetic error assigns `0` silently *(quirk)* | unverified |
| `-l` / `-u` | lower / upper case on assignment; with both, `-u` wins (applied last) | unverified |
| `-n` | nameref (target rules: `spec/lots/L5.md` §5.5) | ref-test |
| `-r` | readonly | ref-test |
| `-x` | export | ref-test |
| `-g` | inside a function, assign at global scope instead of declaring a local (§5.1.2 item 2) | ref-test |
| `-p` | print mode (§5.1.3) | ref-test |
| `-f` | function mode (§5.1.5) | ref-test |
| `-F` | function names only (§5.1.5) | ref-test |
| `+x` | remove export; with `=value` the value is also assigned | ref-test |
| `+n` | remove the nameref attribute, keep the value | unverified |
| `+a` | `name=(...)` is assigned as the literal scalar string `(...)` | unverified |
| `+r` | accepted, no effect: it never removes readonly | ref-test |
| `+i`, `+f`, `+F` | accepted, no effect | unverified |
| `-t`, `-I`, `+l`, `+u`, `+g`, `+A`, `+p`, any other letter | invalid option (table below) | unverified |

#### 5.1.2 Operands
1. `name`, `name=value`, `name+=value`, `name=(...)`, `name+=(...)`, `name[sub]=value`. When the command word is a literal `declare`/`typeset`/`local`/`export`/`readonly`, operands are not split or globbed and `name=(...)` keeps its structure (L4 behaviour on `main`); through a variable (`d=declare; $d x=$v`) they split (recorded by `l4/assign-builtin-and-empty-cmd`).
2. Inside a function `declare`/`typeset` without `-g` declare a local through the L5 cell stack (`spec/lots/L5.md` §5.2 item 5). With `-g`, the write goes to the visible binding of the name; when a local of that name is visible the global write lands on that local cell *(quirk, unverified: the reference has one flat variable map)*.
3. `name` without a value and with no attribute change records `DECLARED` (§4.3) and assigns nothing; an existing value is kept.
4. `name=(...)` replaces the previous contents. Indexed literals accept `[expr]=v` with arithmetic subscripts and continue from the last index + 1 for unkeyed elements. With `-A`, unkeyed elements `(k1 v1 k2 v2)` are read as alternating key/value pairs (unverified). `-i`, `-l`, `-u` are **not** applied to elements of a `name=(...)` operand *(quirk, unverified)*.
5. `name+=value`: with `-i` the sum is evaluated; on an indexed array it appends to element 0 (unverified).
6. Under `set -a`, scalars assigned by `declare` are exported (unverified).
7. Names such as `__proto__`, `constructor`, `toString` are ordinary names (ref-test; S10).

#### 5.1.3 Print mode (`-p`)
1. `declare -p name...`: one line per name, in argument order. Scalar: `declare <flags> name=<v>` with `<flags>` from `attr_letters` (`--` when no letter applies; letters in the fixed order `i l n r u x`) and `<v>` from `quote_double` (ref-test: `declare -rx x="42"`). Declared without a value: `declare -- x` (unverified).
2. Indexed array: `declare -a name=([0]="v" [3]="w")`, ascending indices, values through `quote_double`; empty: `declare -a name=()`. **Only `-a` is ever shown** for an indexed array, even when it is readonly or exported *(quirk, ref-test)*.
3. Associative array: `declare -A name=(['k']=v ['k2']='a b')`, keys through `quote_key` and sorted, values through `quote_safe`, and no space before `)` *(quirk: GNU bash double-quotes values and ends with ` )`; ref-test)*. An empty one is `declare -A name=()` (unverified).
4. A name that is neither set nor declared prints `bash: declare: NAME: not found`, status 1, and the other names still print (ref-test; the text says `declare` also for `typeset`).
5. `declare -p` with no name lists every variable (scalars, indexed and associative arrays, visible locals), sorted by name, each in the form of items 1–3; names starting with `BASH_` and declared-without-value names are skipped. Filters combine with AND: `-x`, `-r`, `-n`, `-a`, `-A` restrict the listing; `-i`, `-l`, `-u` do not filter (ref-test).
6. `quote_double`: `"..."` escaping `\`, `"`, `$` and `` ` ``; when the value holds any byte below `0x20` or `0x7F`, the whole value is written as `$'...'` with `\a \b \t \n \v \f \r \e \' \\` and other control bytes as three-digit octal `\NNN` (unverified for the octal form).
7. `quote_safe`: bare when every byte is in `[A-Za-z0-9_/.:@%+,=-]`; `''` when empty; `$'...'` (item 6 rules) when a control byte is present; else single-quoted with `'\''` for an embedded quote.

#### 5.1.4 Listings without `-p`
1. `declare` / `typeset` with no operand and no option: `name=<quote_safe value>` lines for scalars only, sorted; arrays, functions and `BASH_*` names are skipped (ref-test).
2. `declare -a` / `declare -A` with no operand: the matching arrays only, in the item 2–3 forms of §5.1.3 (unverified).
3. `declare -r`, `-x`, `-i` (and other attribute options) with no operand and no `-p`: the unfiltered listing of item 1 *(quirk, unverified)*.

#### 5.1.5 Functions (`-f`, `-F`)
1. `declare -F`: `declare -f name` per function, sorted (ref-test). `declare -F name...`: each existing name on its own line; status 1 if any is missing, with no message (ref-test).
2. `declare -f` with no operand: for each function, sorted, the four lines `name ()`, `{`, `    # function body`, `}` — the reference stores no function source *(quirk, unverified; Q-F1)*.
3. `declare -f name...`: prints nothing; status 0 when every name is a function, else 1 with no message (ref-test; Q-F1).
4. `-f` and `-F` never assign; other options given with them are ignored.

#### 5.1.6 Errors
| Condition | stderr | Status | Fatality | Basis |
|---|---|---|---|---|
| invalid option letter `X` (with `-` or `+`) | `bash: typeset: -X: invalid option` (`+X` for the `+` form; always `typeset`, no usage line) | 2 | recoverable, nothing changed | unverified |
| invalid name (`1x=2`, `a-b`, `a[1]` without `=`): status | — | 1 | recoverable, later operands still processed | ref-test |
| invalid name: message text | ``bash: typeset: `1x': not a valid identifier`` (name part only, without `=value`) | 1 | recoverable | unverified |
| assignment to a readonly name (also `+r` then assign) | `bash: NAME: readonly variable` | 1 | **fatal** | ref-test |
| `-A` on a non-empty indexed array | `bash: declare: NAME: cannot convert indexed to associative array` | 1 | recoverable | unverified |
| `name=(...)` without `-A` on an associative array | `bash: declare: NAME: cannot convert associative to indexed array` | 1 | recoverable | unverified |
| `-n` with an invalid target | ``bash: declare: `VAL': invalid variable name for name reference`` | 1 | recoverable | L5 §5.5 |
| `-p name` not found | `bash: declare: NAME: not found` | 1 | recoverable | ref-test |
| `-f`/`-F` name not a function | none | 1 | recoverable | ref-test |
| `-A` on an empty indexed array; `-a -A` together; `declare -r x` on a readonly `x` with no value | none | 0 | — | unverified |
| array literal over `maxArrayElements` / `maxStringLength` | §5.12 | 126 | limit | ref-test |

### 5.2 `local` (L6a-1; the scope mechanism is `spec/lots/L5.md` §5.2)
1. Outside a function: `bash: local: can only be used in a function`, status 1, recoverable (L5).
2. Options: `-a`, `-n`, `-p` are recognised and may be bundled; **every other letter is accepted and ignored** (`-r -x -i -A -l -u -g`, L5 §5.2 item 3) *(quirk)*. `--` is an empty option group and does **not** end option parsing; an argument starting with `-` that contains `=` is an operand (unverified).
3. Invalid name: ``bash: local: `ARG': not a valid identifier`` quoting the **whole** argument (`1x=3`), status 1, later operands still processed (unverified). Invalid nameref target: ``bash: local: `VAL': invalid variable name for name reference``, status 1 (unverified). Readonly: fatal (L5).
4. `name=(...)` is always indexed. Each `local name=value` in the same frame updates the frame's cell (L5 §4.2).
5. `local` and `local -p` with no operand: `name=value` lines for the **current frame's** locals that hold a value, sorted, with the value **raw** (no quoting) *(quirk; ref-test for the plain form)*.
6. `local -p name`: declares `name` (as `local name`) and prints nothing (unverified).

### 5.3 `readonly` (L6a-1)
1. Options (`Scan::ExactWords`): `-a`, `-A`, `-p` are accepted and ignored (`readonly -A m` does **not** create an associative array); `--` ends parsing; **every other word starting with `-` is dropped silently**, at any position, so `readonly -f g` marks nothing as a function and `readonly -Z x` marks `x` *(quirk, unverified)*. There is no option diagnostic.
2. Operands: `name`, `name=value`, `name+=value`, `name=(...)` (indexed), `name[sub]=value` (arithmetic subscript). **No identifier check**: `readonly 1x=2` stores `1x` *(quirk, unverified)*. `readonly name` on a name already readonly is accepted. `readonly` never creates a local, even inside a function (unverified).
3. Assigning a readonly name: `bash: NAME: readonly variable`, status 1, fatal (ref-test).
4. Listing (no operand, with or without `-p`): `declare -r name="value"` per readonly **scalar with a value**, sorted, through `quote_min` (only `\` and `"` escaped, no `$'...'`), and only `-r` is shown even for an exported name *(quirk, ref-test)*.
5. `readonly -p name`: marks `name` readonly and prints nothing (ref-test).

### 5.4 `export` (L6a-1)
1. Options (`Scan::ExactWords`): only the exact words `-n` and `-p`, at any position; `--` is ignored at any position (it does not end parsing). Any other word starting with `-` (`-f`, `-np`, `-Z`) is an operand and fails the identifier check: ``bash: export: `-f': not a valid identifier``, status 1 *(quirk, unverified)*.
2. Operands: `name`, `name=value`, `name+=value`. Invalid name: ``bash: export: `ARG': not a valid identifier`` quoting the **whole** argument, status 1; in normal mode the next operand is still processed; with `-n` the builtin stops at the first invalid name (unverified).
3. `export name` when `name` is unset creates it as the **empty string**, exported *(quirk, ref-test)*; on an existing array name it also creates an empty scalar beside the array (unverified).
4. `export -n name[=v]`: assigns `v` when given, then removes the export attribute and keeps the value; `export -n` alone does nothing, status 0 (ref-test).
5. Listing (no operand, with or without `-p`): `declare -x name="value"` per exported scalar with a value, sorted, through `quote_double`; no other attribute letter is shown (ref-test). `export -p name` ignores `-p` and exports `name` (ref-test).
6. Readonly: `export R=2` and `export -n R=2` on a readonly `R` are fatal with `bash: R: readonly variable` (ref-test).
7. `name+=value` appends without the `maxStringLength` check the other declaration builtins apply *(quirk, unverified)*. Recommended (§9 S-E1, `sandbox`, confirm-only): the kernel keeps the check, so an append past the cap ends with the L4 `maxStringLength` limit result before the string grows; caps test only, no oracle case.

### 5.5 `unset` (L6a-3; cell-stack interplay from `spec/lots/L5.md` §5.2 item 7)
1. Options (`Scan::Modal`): the exact words `-v` and `-f` switch the mode for the following operands, so `unset -f a -v b` is valid; default mode is `-v`. There is **no** `-n`, no bundling and no `--`: each such word is an operand and fails with ``bash: unset: `-n': not a valid identifier``, status 1 *(quirk, unverified)*.
2. `-f name`: removes the function; a missing function is silent, status 0 (ref-test).
3. Variables: a missing name is silent, status 0 (ref-test). Unsetting clears the export attribute (unverified). Through a nameref, `unset ref` unsets the **target** and the nameref stays (unverified).
4. Scope (L5 cell stack): in the frame that declared the local, `unset x` clears the value and `x` stays local (so a later assignment stays local); from a deeper frame it removes that local cell and reveals the next outer value; unsetting a prefix-assignment binding reveals the underlying value (ref-test for the same-frame and in-function forms).
5. Array elements: `unset 'a[i]'` on an indexed array evaluates `i` as arithmetic (an arithmetic error falls back to the leading digits, else 0); a **negative** index counts back among the **set** elements (the k-th element from the end in index order), not from max index + 1 *(quirk on sparse arrays, unverified)*; out of range: `bash: line N: unset: [-K]: bad array subscript`, status 1 (unverified). On an associative array a single-quoted key is literal, a double-quoted key or a key with `$` is expanded, any other key is taken as written (ref-test). `unset 'a[@]'` / `'a[*]'` removes the whole array and any scalar of that name (unverified).
6. **Default mode also removes the function of the same name** (`x=1; f(){ :; }; unset f` removes function `f`; `unset x` removes a function `x` too) *(quirk, unverified; GNU bash removes the function only when no variable of that name exists; Q-U1)*.

| Condition | stderr | Status | Fatality | Basis |
|---|---|---|---|---|
| invalid name (including `-n`, `--`, `-x`) | ``bash: unset: `ARG': not a valid identifier`` | 1 | recoverable, later operands processed | unverified |
| readonly name or element of a readonly array | `bash: unset: NAME: cannot unset: readonly variable` | 1 | recoverable | ref-test |
| `name[i]` when `name` is a scalar | `bash: unset: NAME: not an array variable` | 1 | recoverable | unverified |
| quoted subscript on an indexed array (`unset "a['k']"`) | `bash: unset: 'k': not a valid identifier` (subscript text as written, no backquote) | 1 | recoverable | unverified |
| negative index beyond the first element | `bash: line N: unset: [-K]: bad array subscript` | 1 | recoverable | unverified |

### 5.6 `exec` with a command word (L6a-3; without one: `spec/lots/L5.md` §5.10.5)
1. `exec` with no word, or with `--` as its **first** word, keeps the L5 persistent-redirection behaviour, including `exec -- echo hi` printing nothing *(quirk, L5)*.
2. `exec cmd args`: `cmd` is dispatched again from the builtin step of `spec/lots/L5.md` §5.13 item 2 with `Bypass::None`, so `exec f` calls function `f` and builtins run as builtins. Prefix assignments are visible to `cmd` (ref-test). The redirections written on the `exec` command use the **persistent** policy and stay in effect afterwards (unverified, L5 §5.10.5 last sentence). A write error inside `cmd` is reported without the `bash: ` prefix (`printf: write error: Bad file descriptor`, ref-test).
3. **The shell is not replaced and does not end**: once `cmd` returns, `$?` is its status and the next command runs *(quirk, unverified: the reference's code labels this path a stub; GNU bash ends the shell; Q-X1)*.
4. `exec -a name cmd`, `exec -c cmd`, `exec -l cmd`: the reference has no `exec` options, so the option word is the command: `bash: -a: command not found`, status 127, recoverable *(quirk, unverified)*.
5. `exec nosuch`: `bash: nosuch: command not found`, status 127, recoverable *(quirk, unverified; GNU bash exits a non-interactive shell)*.
6. **Sandbox rule, exact lookup and user scripts (conductor decision: L6a owns user-script execution, slice L6a-3).** `exec` never asks the host for a process and never replaces the kernel instance. After the builtin and function steps, `cmd` is resolved exactly as a plain command (`spec/lots/L2.md` §7.3): (a) a name containing `/` is a path in the VFS or a host mount; an exact `/bin/<n>` or `/usr/bin/<n>` stub runs the registered command `<n>`; any other executable non-directory file is a **user script**; a missing path gives `bash: X: No such file or directory`, 127, a directory or non-executable file `bash: X: Permission denied`, 126 (unverified); (b) a bare name goes through the hash table, then each `PATH` directory: a stub runs the registered command, any other executable file there is a user script and shadows the registered command (unverified); (c) else `bash: X: command not found`, 127. The same lookup serves plain commands, `command cmd`, `exec cmd` and `builtin`'s fall-through (§5.7, §5.8), replacing the `Dispatch::Script` placeholder on `main` (which reports `command not found`, 127).
   **User-script execution.** The kernel reads the file (VFS, or `FsBatch` on a host mount, resumable), checks its length against `maxStringLength` before copying it, and parses it with the L3 parser under its fixed limits, exactly as the L5-5 program stack does for `source` (`spec/lots/L5.md` §4.3). It then runs it as a **child script in a subshell frame**: the subshell snapshot of L5 §5.13 item 5 (variables, functions, options, cwd, fds and `BASHPID` isolated, nothing flows back except files), a `ProgEnd` frame on the program stack counted against `maxSourceDepth` (`bash: source: maximum nesting depth (N) exceeded, ...`, 126, as L5 §5.9.2), and its **own positional parameters** (`$0` the name as resolved, `$1..` the arguments, `$#` complete). `exit N` and the end of the file end the child with that status; `return` outside a function behaves as at script top level; parse errors are reported as for `source` (`bash: NAME: Parse error at ...`, status 1, unverified). A leading `#!` line is a comment; the interpreter it names is never consulted. There is never a host process. Gate 6 holds the security test.

### 5.7 `command` (L6a-3)
1. Options (`Scan::Leading`, bundled): letters `p`, `v`, `V`; **unknown letters are ignored silently** (unverified); `--` ends parsing. With no operand left (`command`, `command --`, `command -v`) the status is 0 (ref-test for `command`).
2. `command name args`: dispatches `name` with functions skipped (`Bypass::Functions`), builtins kept (ref-test).
3. `-p`: the external lookup uses `PATH=/usr/bin:/bin` for this call and bypasses the hash table (ref-test).
4. `-v` / `-V` (`-V` wins when both are given) describe each operand in the order alias, keyword, builtin, function, path containing `/`, registered command (ref-test):

| Kind | `-v` (stdout) | `-V` (stdout) | Basis |
|---|---|---|---|
| alias (L6b-1 table) | `alias ll='ls -l'` | `ll is an alias for "ls -l"` *(quirk: GNU says `aliased to`)* | ref-test, case pending L6b-1 |
| keyword (`for`, `if`, `[[`, ...) | `for` | `for is a shell keyword` | ref-test |
| builtin (the 59 names of L5 §5.13) | `cd` | `cd is a shell builtin` | ref-test |
| function | `f` | `f is a function` (no body, *quirk*) | ref-test |
| name with `/`, an executable non-directory (`-v`) | the name as given | — | ref-test |
| name with `/`, an executable non-directory (`-V`) | — | `p is p` | unverified |
| registered command | the first `PATH` directory holding its executable stub, joined as `dir/name`, else `/usr/bin/name` | `name is dir/name` | ref-test |
| not found, or empty name | nothing | stderr `name: not found` (no `bash: ` prefix) | ref-test |

5. Status of `-v`/`-V`: 0 when every operand was found, else 1 *(quirk: GNU bash returns the status of the last operand)*; ref-test.
6. An executable user script on `PATH` that is not a registered command is reported as not found by `command -v` *(quirk, unverified)*.

### 5.8 `builtin` (L6a-3)
1. `builtin` and `builtin --` give status 0 (ref-test).
2. `builtin name args`: `name` must be one of the 59 builtin names of the L5 id table; otherwise `bash: builtin: NAME: not a shell builtin`, status 1 (ref-test). `builtin -x` gives the same message with `-x` (no option diagnostic, unverified).
3. A listed name runs with functions skipped (`Bypass::Functions`) (ref-test). A listed name without a shell handler (`echo`, `printf`, `pwd`, `kill`, `jobs`, ...) continues to the registered-command lookup, and `bash: NAME: command not found`, status 127, when no command is registered (unverified). `builtin trap` follows the L5 trap subset (L5 §3.4 row 1).

### 5.9 `eval` and `source` rows not owned by L5 (L6a-5)
L5 owns `eval` joining, `--`, `-x` (invalid option and usage), parse errors and flow (`spec/lots/L5.md` §5.9.1), and `source` lookup, missing file, no argument, parse error, positionals, `return` and depth (§5.9.2–§5.9.3). L6a adds the remaining rows:
1. `eval -` runs a command named `-`: `bash: -: command not found`, status 127 (ref-test). Only the first word is checked for an option: `eval echo -x` prints `-x`.
2. `source` strips only a leading `--` (ref-test); any other word starting with `-` is a file name: `source -x` gives `bash: -x: No such file or directory`, status 1 (unverified).
3. `source DIR` on a directory: `bash: DIR: No such file or directory`, status 1 *(quirk: GNU says `is a directory`; ref-test)*. `. ` with no argument uses the word `source` in its message (L5) (unverified for `.`).
4. `shopt sourcepath` is not consulted (always on) (unverified).
5. `source` and `.` are **pre-function** builtins: a function named `source` never runs, so `source(){ echo F; }; source /s.sh c` runs the file. `eval` is a **post-function** builtin outside posix mode, so `eval(){ echo FE; }; eval echo real` calls the function and prints `FE`; in posix mode `eval` is pre-function (`spec/lots/L5.md` §5.13 item 2).
6. **Case 58, expected output (to record).** stdout `-x`, `s:1:a`, `x:1`, `d:1`, `s:1:b`, `s:1:c`, `FE` with `e:127` after the first line; stderr `bash: -: command not found`, `bash: -x: No such file or directory`, `bash: /d: No such file or directory`; exit 0. The snapshot is the authority.

### 5.10 `read` (L6a-4)

#### 5.10.1 Options
`Scan::Anywhere` with bundling: options are recognised anywhere in the argument list; a value letter takes the rest of its word when anything follows, else the next word (`-rn1`, `-n 3`, `-rd ''`, ref-test); `--` makes every later word a name. A value letter that is the last word is ignored and `read` runs with defaults (unverified).

| Option | Effect | Basis |
|---|---|---|
| `-r` | raw: backslash is not special | ref-test |
| `-a A` | split into indexed array `A`, cleared first | ref-test |
| `-d ''` | delimiter is NUL | ref-test |
| `-d D` | delimiter is the first byte of `D`; a multi-byte `D` never matches, so `read` runs to end of input *(quirk)* | unverified |
| `-n N` | at most `N` units, stops at the delimiter; `IFS` splitting and backslash processing apply | ref-test |
| `-N N` | exactly `N` units; ignores the delimiter; no splitting, no backslash processing; the value goes to the first name, or to `REPLY` when no name is given, even with `-a` | ref-test |
| `-p P` | accepted; the prompt is **never printed** (stdout and stderr stay empty) | ref-test |
| `-t T` | §5.10.5 | ref-test |
| `-u FD` | read from fd `FD` of the L5 fd table | ref-test |
| `-s` | accepted, no effect | ref-test |
| `-e`, `-P` | accepted, no effect (`-P` is not a bash option) | unverified |
| `-i X` | ignored; it always consumes the next word when one exists, even inside a bundle (`-itext` consumes the next word) *(quirk, unverified)* | unverified |
| any other letter | skipped silently; there is **no** invalid-option diagnostic *(quirk: GNU prints `invalid option` and usage, status 2)* | unverified |

Numbers: `-n`/`-N`/`-u` take the leading decimal digits (`3abc` is 3); `-t` takes a leading decimal number with an optional fraction (non-numeric is 0).

#### 5.10.2 Errors and statuses
| Condition | stderr | Status | Fatality | Basis |
|---|---|---|---|---|
| `-n`/`-N` value not a non-negative number (`-n -1`, `-n abc`) | none | 1 | recoverable, nothing read | ref-test |
| `-t` negative other than exactly `-1` (`-t -0.5`) | none | 1 | recoverable | ref-test |
| `-u` value negative (`-u -3`) | none | 1 | recoverable | ref-test |
| `-u` value non-numeric | none | 1 | recoverable | unverified |
| `-u FD` not open | `bash: read: FD: invalid file descriptor: Bad file descriptor` | 1 | recoverable | ref-test |
| `-u 1`, `-u 2`, or a write-only fd | `bash: read: read error: FD: Bad file descriptor` | 1 | recoverable | unverified |
| invalid name (`1x`, `a[1]`, `-`) | ``bash: read: `NAME': not a valid identifier`` | 1 | recoverable | unverified |
| readonly target | `bash: NAME: readonly variable` | 1 | **fatal** | ref-test |
| end of input before any byte | none; every name (and `REPLY`) is set to `""`, the `-a` array is cleared | 1 | — | ref-test |
| partial last line without delimiter | none; values are assigned | 1 | — | ref-test |
| stdin redirected from a directory | none | 1 | — | ref-test |
| line over `maxStringLength` | §5.12 | 126 | limit | ref-test |
| fields over `maxArrayElements` | §5.12 | 126 | limit | unverified |

#### 5.10.3 Splitting and backslashes
1. **Default `REPLY`.** When the only name is `REPLY` (implicit, or written `read REPLY`), the whole line is assigned without `IFS` trimming; backslashes are processed unless `-r` *(quirk for the explicit form: GNU bash trims `read REPLY`; ref-test for the implicit form)*.
2. **Names.** Fields are split with the current `IFS` (default when unset): leading `IFS` whitespace is skipped; a leading non-whitespace `IFS` byte yields an empty first field; two adjacent non-whitespace `IFS` bytes yield an empty field; a trailing one does not. The last name receives the rest of the line **as written** (inner separators kept), minus trailing `IFS` whitespace and minus one trailing non-whitespace `IFS` byte when no other non-whitespace `IFS` byte occurs in that rest. Names beyond the fields are set to `""` (ref-test). Empty `IFS`: one field (none for empty input) (ref-test).
3. **`-a`.** The fields become elements `0..n-1` of the cleared array (ref-test). An associative target raises no error (unverified; the snapshot records the resulting state).
4. **Backslashes without `-r`.** Backslash-newline is a line continuation whatever the delimiter; backslash before the delimiter yields a literal delimiter; any other `\X` protects `X` from splitting and becomes `X` (ref-test). With `-n`, `\X` counts as one unit and continuation applies only when the delimiter is newline (ref-test).
5. `read` splitting is its own mode of `split.rs` (it differs from word splitting in the last-name rule); word splitting is unchanged.

#### 5.10.4 Counts and statuses of `-n`/`-N`
`-n N` returns 0 when `N` units were read or the delimiter was hit, 1 at end of input before that; `-n 0` assigns `""` with status 0 (ref-test). Units are **bytes** of the input (the reference counts code units of a byte-packed string, so a UTF-8 character of 3 bytes counts 3) *(quirk: GNU counts characters; unverified)*.

#### 5.10.5 `-t` (never waits)
1. `-t 0` (or a non-numeric value): returns 0 **without reading**, after clearing the `-a` array or setting every name and `REPLY` to `""` *(quirk: GNU leaves them untouched; ref-test for status and empty `REPLY`)*. It is evaluated before `-u`, so `read -t 0 -u 9` returns 0 (unverified).
2. `-t T` with `T > 0`, and `-t -1`: an ordinary read of the available input; 1 on empty input (ref-test).
3. **Sandbox rule (S11).** `read -t` never sleeps, never reads the host clock and never yields on a timer; the kernel's input is complete when `read` runs (a pipe from an earlier stage, a file snapshot, here-document or the exec stdin), so the timeout can never fire.

#### 5.10.6 Input source and offsets
1. With `-u FD` (FD > 0 and not a dup of fd 0): the fd entry (readable kinds `Input`, `ReadWrite`, `Stdin` of `spec/lots/L5.md` §4.4). Otherwise fd 0 of the command (pipe, here-string, here-document, redirection, or the stdin owned by the enclosing loop or group, L5 §5.10.6).
2. `read` consumes exactly through the delimiter (or the unit count) and advances the shared offset of the entry it read, so the next `read` or command continues there (ref-test, L5 `l5/redir-loop-stdin-ownership`).
3. When `read` runs under `command`, `builtin` or `exec`, a `<&N` redirection on that command is **not** advanced *(quirk, unverified; the snapshot of `l6a/read-wrapped-offset` decides)*.
4. An empty redirection inside a redirected loop (`read x </dev/null` inside `while ...; done <f`) reads the loop's input in the reference *(quirk, unverified)*: recorded by case `l6a/read-empty-redirect`; if the L5 fd table cannot express it, the conductor takes it to §9.

### 5.11 `mapfile` / `readarray` (L6a-4)
1. **Options** (`Scan::ExactWords`, no bundling): `-d D`, `-n N`, `-O N`, `-s N`, `-t`, each a separate word with its value in the next word; `-n3` or `-tn3` are unknown words and are skipped silently *(quirk, unverified)*. Every other word starting with `-` is skipped, `--` included. The **last** non-option word is the array name (default `MAPFILE`). A value option that is the last word is skipped.

| Option | Effect | Basis |
|---|---|---|
| `-d ''` | splits on NUL | ref-test |
| `-d D` | splits on the whole string `D` (multi-byte works, unlike `read`) | unverified |
| `-n N` | at most `N` lines; 0 means all | ref-test |
| `-n N`, `N < 0` | reads every delimited line and drops a final unterminated one *(quirk)* | unverified |
| `-O N`, `N > 0` | origin: elements are stored from index `N` and the existing elements are kept | ref-test |
| `-O 0` | clears the array first *(quirk: GNU keeps the elements)* | unverified |
| `-O N`, `N` above `2^53 - 1` | `mapfile: invalid array origin`, status 1 (the origin is not a safe integer) | unverified |
| `-s N` | skip the first `N` lines | ref-test |
| `-t` | strip the delimiter; a CR before it is kept | ref-test |
| `-u FD` | the option and its value are swallowed and stdin is still read *(quirk, unverified; Q-M1)* | unverified |
| `-C cb`, `-c q` | swallowed; the callback **never runs** *(quirk, unverified)* | unverified |

2. Non-numeric `-n`/`-s`/`-O` values are 0. Without `-t` the delimiter stays in each element, except NUL, which is never kept. Each line is cut at its first NUL byte; a trailing unterminated line is kept (ref-test).
3. **Consumption** *(quirk, unverified)*: `mapfile` consumes **all** of its stdin even with `-n`, so `{ mapfile -n1 a; read b; } <f` leaves `b` empty. Each line charges one work unit.
4. With Q-M1 answered "diverge", `-u FD` reads fd `FD` through `read_line` and advances its offset like `read -u` (§3.4 row 3).
5. An associative or scalar target raises no error (unverified; the snapshot records the state). Directory input: status 0, empty array (ref-test).
6. **Element limit (kernel rule, §9 S-A1).** Before the first element is stored, the final element count (kept elements when `-O N > 0`, plus the lines to store after `-s` and `-n`) is checked against `maxArrayElements`; over the cap, the builtin ends with the L4 limit result `bash: array element limit exceeded (N)`, exit 126, `limitName "maxArrayElements"` (`Fail::Elements`, the same result as `a=(...)` in `l4/cap-string-and-array`), and the target array is left exactly as it was. Lines are collected into a scratch list first, so no partial store is possible.

| Condition | stderr (no `bash: ` prefix unless shown) | Status | Fatality | Basis |
|---|---|---|---|---|
| invalid array name | `mapfile: NAME: not a valid identifier` | 1 | recoverable | unverified |
| negative origin | `mapfile: invalid array origin` | 1 | recoverable | ref-test |
| readonly array (checked before reading any input) | `mapfile: NAME: readonly variable` | 1 | **fatal** | unverified |
| more elements than `maxArrayElements` | reference: `mapfile: array element limit exceeded (N)`, status 1, recoverable, array unchanged (unverified). **Kernel (§9 S-A1, `sandbox`, confirm-only):** the L4 limit result `bash: array element limit exceeded (N)` (`Fail::Elements`) | 126 | limit | unverified |
| a line over `maxStringLength` | `bash: mapfile: string length limit exceeded (N bytes)` | 126 | limit | ref-test |

### 5.12 Limits and sandbox rules (all slices)
| Surface | Bound | Result when exceeded | Owner |
|---|---|---|---|
| `read` line length (bytes accumulated before the delimiter, continuations included) | `maxStringLength`, checked before each growth | `bash: read: string length limit exceeded (N bytes)`, 126, `limitName "maxStringLength"` (ref-test) | L6a-4 |
| `read -a` / `read` fields | `maxArrayElements` | `bash: array element limit exceeded (N)`, 126, `"maxArrayElements"` (unverified) | L6a-4 |
| `read`/`mapfile` total input | `maxInputBytes` where the input entered the shell (exec stdin, file snapshot, here-document: L1b, L5 §4.4); nothing new | L1b/L5 texts | — |
| `mapfile` line count | `maxArrayElements`, counting the kept elements (`-O N > 0`) plus the new lines, checked **before** the first element is stored | `bash: array element limit exceeded (N)`, 126, `"maxArrayElements"`; the array is unchanged (§9 S-A1) | L6a-4 |
| `mapfile` line length | `maxStringLength` | `bash: mapfile: string length limit exceeded (N bytes)`, 126 | L6a-4 |
| `mapfile` work | one `maxWorkUnits` unit per line plus one per `BYTE_CHUNK` of copied bytes | L2 work text, 126 | L6a-4 |
| array literals of `declare`/`local`/`readonly` | `maxArrayElements` and `maxStringLength` of the literal bytes | `bash: array element limit exceeded (N)` / `array assignment string limit exceeded (N bytes)` (prefix to confirm by snapshot), 126 (ref-test) | L4, unchanged |
| arguments after expansion | `maxArrayElements` | `bash: expanded argument element limit exceeded (N)`, 126 (L4) | L4 |
| scalar `+=` in `declare`, `typeset`, `local`, `readonly`, `export` | `maxStringLength`, checked before growth (`export` included: §9 S-E1) | L4 `maxStringLength` text, 126 | L6a-1, L6a-2 |
| listings (`declare -p`, `export -p`, `readonly`, `local`, `declare -F`) | `maxOutputSize` | L2 output text, 126; partial output as recorded by case 23 | L6a-1, L6a-2 |
| `eval`/`source` nesting and text | `maxSourceDepth`, `maxStringLength` | `spec/lots/L5.md` §5.9.3, §4.3 | L5 |
| `exec` without a command word | `maxFileDescriptors` | L5 §5.10.7 | L5 |
| `exec cmd`, `command cmd`, `builtin cmd` | `maxCommandCount` is charged once per simple-command node, so the re-dispatched command is not charged again (unverified, caps test of §7 gate 4); `maxCallDepth` for a wrapped function call | L2/L5 texts | L6a-3 |

Sandbox rules: no L6a builtin issues a host request other than the existing `FsBatch` (host-mount `source` and PATH stats, `read -u` on a host-mount file snapshot) (S2); `exec`, `command`, `builtin` never spawn (§5.6 item 6); `read -t` never touches a clock (§5.10.5 item 3); names such as `__proto__` stay ordinary in every listing and in `ExecResult.env` (S10).

#### 5.12.1 Array index growth (all slices; the L4 rule, unchanged)
- **Rule.** Indexed arrays are **sparse**: `ShellArray::Indexed` stores `(index, value)` pairs sorted by index, so memory grows with the number of elements, never with the index value. A subscript is evaluated as arithmetic and truncated to an integer; a non-negative result up to `i64::MAX` is a valid index; a negative one counts back from the end (L4 `array_index`). Every insertion of a **new** element checks the element count against `maxArrayElements` **before** storing (L4 `set_indexed`, `Fail::Elements`, exit 126); replacing an existing element never fails on the count.
- **Forms covered.** `declare a[999999999]=x`, `a[4000000000]=y`, `i[2**40]=v`, `a+=(z)` after a huge index (next index = max + 1, no overflow below `i64::MAX`), `unset 'a[4000000000]'` (removes one pair), and `mapfile -O N` (`N` up to `2^53 - 1`, larger is `invalid array origin`, §5.11). `read` cannot target an element (`read 'a[1]'` is an invalid identifier, §5.10.2) and `read -a` always stores from index 0.
- **Listings.** `declare -p` and `${!a[@]}` walk only the stored pairs (cost linear in the element count).
- Case 64 records the reference output; gate 4 checks that a huge index costs no more memory than a small one.

---

## 6. Room-1 oracle cases (`test/cases/l6a/`, all "to record")

Room 1 records each case against `just-bash@3.6.0` with the L10a schema (`id: "l6a/<name>"`, `title`, `files?`, `env?`, `replaceEnv?`, `cwd?`, `engine?`, `capture?`, `steps`). No expected output below is a recorded fact. Every case sets `capture: { coverage: true }` unless noted, so gate 3 compares hit sequences. Groups A–D are strict parity (`divergence: null`) unless §6.0 says otherwise; Group E holds the expected divergences that §9 may decide, asserted directly on `@sentropic/bash`. Cases use only constructs on `main` after L5 (functions, `[[ ]]`, `case`, redirections, `eval`, `source`, `exec` redirections, `cat`, `echo`, `printf`, `pwd`, `ls`, `grep`, `cd`, `set`, `shopt`, process substitution) and the builtins of their own slice; no shim command.

### 6.0 Case to slice to feature table
| Cases | Slice whose exit includes them | Required features (all must have landed) | Status at that slice |
|---|---|---|---|
| 1–14, 22, 23, 64 | L6a-1 | option parser, formatter, `declare`/`typeset`, array index rule | parity |
| 15–21, 24 | L6a-2 | `local`, `readonly`, `export` surfaces and listings | parity |
| 25–30, 33–38, 66 | L6a-3 | `unset`, `command`, `builtin`, describer, `exec cmd` write path | parity |
| 31, 32 | L6a-3 | `exec cmd` | parity; if Q-X1 diverges, recorded with `divergence` = §3.4 row 2 and asserted on case 62 |
| 68 | L6a-3 | `command`/`exec` and user-script execution (§5.6 item 6) | parity |
| 39–49, 51, 52, 54–57, 69 | L6a-4 | line reader, `read`, `mapfile` | parity; case 55 carries §3.4 row 3 for its `-u` step if Q-M1 diverges |
| 53 | L6a-4 | `read -a` and `mapfile` element limits | `read` step parity; `mapfile` step recorded with `divergence` = §3.4 row 4 and asserted on the kernel rule of §5.11 item 6 once S-A1 is confirmed |
| 50 | L6a-4 | `read` under `command`/`builtin` (L6a-3) | `pending-l6a-3` until L6a-3 has merged |
| `l5/redir-loop-stdin-ownership` (L5 case 37) | L6a-4 | `read` | leaves `pending-l6a` |
| 58–60, 65, 67, `l5/dispatch-command-builtin` (L5 case 77) | L6a-5 | all earlier slices | parity |
| 61, 62 | L6a-3 | `unset`, `exec cmd` | expected divergence, only if Q-U1 / Q-X1 diverge (§3.4 rows 1–2) |
| 63 | L6a-4 | `mapfile -u` | expected divergence, only if Q-M1 diverges (§3.4 row 3) |

L6a-1 merges before every other slice (§2), so `declare -p` is available to every later case. A Group E case whose question keeps parity is dropped, and the matching parity step stays as recorded.

### Group A — Slices L6a-1 (cases 1–14, 22, 23) and L6a-2 (cases 15–21, 24): declaration builtins, 24 cases
1. `l6a/decl-attrs-assign`: `declare -i n=2+3 e=1/0; declare -l lo=ABC; declare -u up=abc; declare -lu b=Mixed; declare -i a; a+=5; a+=2; echo "$n|$e|$lo|$up|$b|$a"; declare -i arr=(1+1 2); declare -u ua=(x y); echo "${arr[0]}|${ua[*]}"`.
2. `l6a/decl-print-scalars`: ``declare -rx x=42; declare -i i=3; declare -n r=x; declare -l l=A; declare -u u=a; declare -- p='a"b$c`d\e'; declare ctl=$'t\tn\nb\x01'; declare d; declare -p x i r l u p ctl d`` (the `p` value holds `"`, `$`, a backquote and `\`).
3. `l6a/decl-print-arrays`: `a=([3]=w [0]='v "q"'); declare -r -a ra=(1); declare -a e=(); declare -A m=([b]='a b' [a]=v [c]='' [d]=$'x\ty' [e]="it's"); declare -A em=(); declare -p a ra e m em`.
4. `l6a/decl-print-all-filters`: `replaceEnv: true`, `env: { "X": "1" }`, `export X; s=1; readonly ro=2; declare -n nr=s; a=(1); declare -A m=([k]=v); BASH_X=1; declare u; declare -p; echo --; declare -px; echo --; declare -pr; echo --; declare -pn; echo --; declare -pa; echo --; declare -pA; echo --; declare -paA; echo --; declare -pi`.
5. `l6a/decl-bare-listings`: `replaceEnv: true`, `s='x y'; t=plain; e=; a=(1 2); declare -A m=([k]=v); f(){ :; }; declare; echo --; declare -a; echo --; declare -A; echo --; declare -r; echo s:$?`.
6. `l6a/decl-functions`: `g(){ :; }; f(){ echo x; }; declare -F; declare -F f nosuch; echo s:$?; declare -f; declare -f f; echo s:$?; declare -f nosuch; echo s:$?; typeset -F g`.
7. `l6a/decl-option-errors`: steps `declare -Z x=1; echo "s:$? [${x-unset}]"`, `declare +l y; echo s:$?`, `typeset -t z; echo s:$?`, `declare -I w; echo s:$?`.
8. `l6a/decl-name-errors`: `declare 1x=2 ok=3 a-b; echo "s:$? $ok"; declare 'a[1]'; echo s:$?; typeset 9=1; echo s:$?; declare -p nosuch; echo s:$?; typeset -p ok nosuch2; echo s:$?`.
9. `l6a/decl-array-conversions`: `a=(1 2); declare -A a; echo s:$?; declare -p a; declare -A m=([k]=v); declare m=(x); echo s:$?; declare -p m; e=(); declare -A e; declare -p e; declare -a -A both; declare -p both; declare -r q; declare -r q; echo q:$?`.
10. `l6a/decl-plus-forms`: `declare -x e=1; declare +x e; declare -p e; declare +x f=2; declare -p f; x=1; declare -n r=x; declare +n r; declare -p r; declare +a s=(x y); echo "[$s]"; declare +i +f +F z=1; echo "s:$? $z"`.
11. `l6a/decl-late-options-readonly`: steps `declare x=1 -r; x=2; echo unreachable` (fatal), `declare -r R=1; declare +r R; R=2; echo unreachable`, `declare -r Q=1; declare -r Q; echo ok:$?; declare Q=3; echo unreachable`.
12. `l6a/decl-global-in-function`: `L=outer; f(){ local L=in; declare -g G=1; declare -g L=g; echo "f:$L"; declare -gx GX=2; }; f; echo "$G|$L|$GX"; declare -p GX`.
13. `l6a/decl-assoc-pairs-append`: `declare -A p=(k1 v1 k2 v2); declare -p p; a=(x); declare a+=y; echo "${a[*]}"; declare -i n=5; declare n+=3; echo $n; s=ab; declare s+=cd; echo $s`.
14. `l6a/decl-allexport-dynamic`: `set -a; declare v=1; declare -p v; set +a; d=declare; w='a b'; $d q=$w; echo "[$q]"; typeset t=$w; echo "[$t]"`.
15. `l6a/local-listing-options`: `f(){ local a=1 b='x y' c; local -a arr=(1); local; echo --; local -p; local -p q; echo "[${q-unset}]"; local -x -i -A m=1+1; echo "$m"; local -- d=4; echo "$d"; local -z=1; echo s:$?; }; g=1; f`.
16. `l6a/local-errors`: steps `f(){ local 1x=3 ok=1; echo "s:$? $ok"; local -n r=@; echo s:$?; }; f` and `local -p; echo s:$?`.
17. `l6a/readonly-forms`: `readonly a=1 b; readonly -a arr=(1 2); readonly -A as=(x y); declare -p arr as; readonly -f g; readonly -Z z=1; readonly 1x=2; echo s:$?; readonly i[2]=5; declare -p i; readonly -- c=3; readonly p+=q; echo "$p|$c|$z"; readonly -p`.
18. `l6a/readonly-listing`: `replaceEnv: true`, `readonly r1='a"b\c$d' r2=$'t\tx'; export r3=1; readonly r3; readonly r4; readonly; echo --; readonly -p; echo --; readonly -p r5; echo "[${r5-unset}]"; r5=1; echo unreachable`.
19. `l6a/readonly-in-function`: `f(){ readonly fr=1; }; f; echo "$fr"; readonly rr=1; readonly rr; echo ok:$?; rr=2; echo unreachable`.
20. `l6a/export-forms`: `replaceEnv: true`, `export A=1 B; export -p; echo --; export; echo --; export -n A; echo "[$A]"; export -p; export -n; echo n:$?; export -- C=3 --; echo "$C"; export -p D; declare -p D; export U; declare -p U; arr=(1); export arr; declare -p arr; s=a; export s+=b; echo $s`.
21. `l6a/export-errors`: steps `export 1x=2 ok=1 -f; echo "s:$? $ok"; export -np; echo s:$?`, `export -n 1y ok2=v; echo "s:$? [${ok2-unset}]"`, `readonly RO=1; export RO=2; echo unreachable`, `readonly RN=1; export -n RN=2; echo unreachable`.
22. `l6a/decl-array-cap`: `engine: { executionLimits: { maxArrayElements: 3 } }`, steps `declare -a a=(1 2 3 4); echo unreachable`, `f(){ local -a l=(1 2 3 4); }; f; echo unreachable`, `readonly -a r=(1 2 3 4); echo unreachable` — exit 126, `limitName`.
23. `l6a/decl-listing-output-cap`: `engine: { executionLimits: { maxOutputSize: 64 } }`, `v=0123456789; v=$v$v$v$v$v$v$v$v; declare -p v; echo unreachable` — limit result; whether a partial line is written is taken from the snapshot.
24. `l6a/decl-special-names`: `declare __proto__=1 constructor=2; export toString=3; declare -p __proto__ constructor toString; constructor+=x; declare -p constructor; export -p` (S10).

### Group B — Slice L6a-3 (`unset`, `exec cmd`, `command`, `builtin`: 14 cases)
25. `l6a/unset-vars-modes`: `x=1; y=2; unset x; echo "[${x-unset}]"; f(){ :; }; g(){ :; }; unset -f f; f 2>/dev/null; echo f:$?; unset -v y -f g; echo "[${y-unset}]"; g 2>/dev/null; echo g:$?; unset nosuch; unset -f nosuch; echo s:$?`.
26. `l6a/unset-errors`: `unset -n r; echo s:$?; unset -- x; echo s:$?; unset -vf a; echo s:$?; unset 1x ok; echo s:$?; readonly R=1; unset R; echo "s:$? $R"; readonly -a RA=(1 2); unset 'RA[0]'; echo s:$?; s=1; unset 's[0]'; echo "s:$? $s"`.
27. `l6a/unset-indexed-elements`: `a=(0 1 2 3 4); unset 'a[1]'; echo "${!a[*]}"; unset 'a[-1]'; echo "${!a[*]}"; unset 'a[1+1]'; echo "${!a[*]}"; b=([0]=x [5]=y [9]=z); unset 'b[-2]'; echo "${!b[*]}"; unset 'b[-9]'; echo s:$?; c=(1 2); c=s; unset 'c[@]'; echo "[${c-unset}]"; d=(1); unset "d['k']"; echo s:$?`.
28. `l6a/unset-assoc-keys`: `declare -A m=([a]=1 [x]=2 [lit]=3 ['a b']=4 ['$k']=5); k=x; unset 'm[$k]'; unset "m[a]"; unset 'm[a b]'; declare -p m` — single-quoted `$k` is literal, double-quoted expands (§5.5 item 5).
29. `l6a/unset-nameref-export`: `x=1; declare -n r=x; unset r; echo "[${x-unset}]"; declare -p r; export E=1; unset E; E=2; declare -p E` (`declare -p` needs L6a-1: the case runs at the later of L6a-1 and L6a-3).
30. `l6a/unset-local-scopes`: `x=g; f(){ local x=f; unset x; echo "f:[${x-unset}]"; x=again; g; echo "f2:$x"; }; g(){ echo "g:[${x-unset}]"; }; f; echo "top:$x"; h(){ local y=h; k; echo "h:$y"; }; k(){ unset y; echo "k:[${y-unset}]"; }; y=outer; h; t(){ unset z; echo "t:[${z-unset}]"; }; z=base; z=temp t; echo "$z"`.
31. `l6a/exec-command-word`: `exec echo hi; echo after:$?; f(){ echo "F:$1"; return 3; }; exec f a; echo f:$?; exec nosuch; echo s:$?; exec -a n echo x; echo a:$?; exec -c echo y; echo c:$?; exec -l echo z; echo l:$?; g(){ echo "v=$v"; }; v=pre exec g; echo "[${v-unset}]"`.
32. `l6a/exec-cmd-redirections`: `exec echo one >/o; echo two; exec >&2; cat /o; exec printf 'p\n' 3>/t; echo q >&3; cat /t` — redirections on `exec cmd` persist (§5.6 item 2).
33. `l6a/command-dispatch`: `true(){ echo F-true; }; command true; echo c:$?; f(){ echo F; }; command f; echo f:$?; command; echo n:$?; command --; echo d:$?; command -x true; echo x:$?; command -- true; echo dd:$?; command command echo cc`.
34. `l6a/command-p-path`: `PATH=/nowhere; command ls / >/dev/null; echo plain:$?; command -p ls / >/dev/null; echo p:$?; echo "$PATH"`.
35. `l6a/command-v`: `f(){ :; }; command -v for echo f cd ls nosuch; echo s:$?; command -v ''; echo e:$?; command -v /bin/ls; echo p:$?; command -v; echo none:$?; PATH=/bin:/usr/bin; command -v ls`.
36. `l6a/command-V`: `f(){ :; }; command -V for echo f cd ls nosuch; echo s:$?; command -vV echo; command -Vv if; command -V /bin/ls`.
37. `l6a/builtin-dispatch`: `cd(){ echo F-cd; }; builtin cd /; pwd; builtin; echo n:$?; builtin --; echo d:$?; builtin ls; echo l:$?; builtin -x; echo x:$?; builtin command echo hi; builtin echo hi2; echo e:$?; builtin jobs; echo j:$?`.
38. `l6a/command-count-wrapper`: `engine: { executionLimits: { maxCommandCount: 4 } }`, `command true; builtin true; exec true; command true; echo fifth` — pins the charging rule of §5.12 (the snapshot says whether `fifth` runs).

### Group C — Slice L6a-4 (`read`, `mapfile`: 19 cases)
39. `l6a/read-ifs-fields`: `read a b c <<< '  one  two   three four  '; echo "[$a][$b][$c]"; read a b c <<< 'x'; echo "[$a][$b][$c]"; IFS=: read a b c <<< ':x::y:'; echo "[$a][$b][$c]"; IFS=: read a b <<< 'p:q:r:'; echo "[$a][$b]"; IFS=: read a b <<< 'p:q:'; echo "[$a][$b]"; IFS= read -r l <<< '  sp  '; echo "[$l]"; IFS='x ' read a b <<< ' 1x 2 x3 '; echo "[$a][$b]"`.
40. `l6a/read-reply`: `read <<< '  lead  trail  '; echo "[$REPLY]"; read REPLY <<< '  lead  '; echo "[$REPLY]"; read -r <<< 'a\b'; echo "[$REPLY]"; read <<< 'a\b'; echo "[$REPLY]"`.
41. `l6a/read-backslash`: `files: { "/bs": "a\\\nb c\nd\\ e f\nx\\,y,z\nraw\\n\n" }` (content: `a\`, newline, `b c`, newline, `d\ e f`, newline, `x\,y,z`, newline, `raw\n`, newline), `exec 3</bs; read -u3 p q; echo "[$p][$q]"; read -u3 p q; echo "[$p][$q]"; read -u3 -d , p; echo "[$p]"; read -u3 l; echo "[$l]"; read -r -u3 l; echo "[$l]"`.
42. `l6a/read-delim-counts`: `read -d , a <<< 'x,y'; echo "[$a]"; printf 'n1\0n2\0' >/z; read -d '' a </z; echo "[$a]"; read -n 3 a <<< 'abcdef'; echo "[$a]"; read -n3 b <<< 'ab'; echo "s:$? [$b]"; read -rn1 c <<< 'xyz'; echo "[$c]"; read -N 4 d <<< $'ab\ncd'; echo "[$d]"; read -n 0 e <<< 'q'; echo "s:$? [$e]"; read -d xy f <<< 'axyb'; echo "s:$? [$f]"; read -N 2 -a arr <<< 'zz'; echo "[$REPLY][${arr[*]-unset}]"; read -n 2 g <<< $'\xc3\xa9x'; echo "[${#g}]"; read -n 2 h <<< 'a\bc'; echo "[$h]"`.
43. `l6a/read-array`: `a=(old old old old); read -a a <<< 'x y'; declare -p a; IFS=, read -ra b <<< '1,,3'; declare -p b; declare -A m; read -a m <<< 'k v'; declare -p m; read -a e </dev/null; echo "s:$? ${#e[@]}"` (`declare -p` from L6a-1: the case runs at the later of L6a-1 and L6a-4).
44. `l6a/read-eof-status`: `read x </dev/null; echo "s:$? [$x]"; y=keep; read y </dev/null; echo "[$y]"; printf abc >/p; read z </p; echo "s:$? [$z]"; read d </; echo d:$?`.
45. `l6a/read-ignored-options`: `read -p 'prompt> ' -s -e -P a <<< 'v'; echo "[$a]"; read -i init -r b <<< 'w'; echo "[$b]"; read -Z c <<< 'q'; echo "s:$? [$c]"; read d -r <<< 'a\b'; echo "[$d]"; read -- -r <<< 'z'; echo s:$?; read -d <<< 'm'; echo "s:$? [$REPLY]"`.
46. `l6a/read-timeout`: `read -t 0 a <<< 'x'; echo "s:$? [$a]"; REPLY=old; read -t 0 <<< 'y'; echo "[$REPLY]"; read -t 0.5 b <<< 'v'; echo "s:$? [$b]"; read -t -0.5 c <<< 'w'; echo s:$?; read -t -1 d <<< 'u'; echo "s:$? [$d]"; read -t 1 e </dev/null; echo s:$?; read -t 0 -u 9; echo u:$?; read -t abc f <<< 'q'; echo "s:$? [$f]"`.
47. `l6a/read-fd-sources`: `printf 'l1\nl2\nl3\n' >/f; exec 3</f; read -u 3 a; read -u3 b; echo "$a|$b"; read -u 9 c; echo s:$?; read -u 1 c; echo s1:$?; read -u -3 c; echo neg:$?; exec 4>/w; read -u 4 c; echo wo:$?; read -u3 -N 2 d; echo "[$d]"`.
48. `l6a/read-name-errors`: steps `read 1x <<< 'v'; echo s:$?; read 'a[1]' <<< v; echo s:$?; read -n -1 x <<< v; echo s:$?; read -n abc x <<< v; echo "s:$? [$x]"` and `readonly R=1; read R <<< v; echo unreachable`.
49. `l6a/read-loop-offsets`: `printf 'a\nb\nc\nd\n' >/f; { read x; read y; } </f; echo "$x$y"; while read l; do echo "[$l]"; read skip; done </f; exec 3</f; read -u3 one; cat <&3`.
50. `l6a/read-wrapped-offset`: `printf '1\n2\n3\n4\n' >/f; exec 3</f; read a <&3; command read b <&3; builtin read c <&3; read d <&3; echo "$a|$b|$c|$d"` (§5.10.6 item 3).
51. `l6a/read-empty-redirect`: `printf 'L1\nL2\n' >/f; while read x; do read y </dev/null; echo "[$x][$y]"; done </f` (§5.10.6 item 4).
52. `l6a/read-mapfile-line-cap`: `engine: { executionLimits: { maxStringLength: 16 } }`, `files: { "/big": "<40 x a>\n" }`, steps `read x </big; echo unreachable` and `mapfile -t a </big; echo unreachable` — exit 126 with the §5.12 texts.
53. `l6a/read-mapfile-array-cap`: `engine: { executionLimits: { maxArrayElements: 3 } }`, steps `read -a a <<< '1 2 3 4'; echo unreachable` and `printf '1\n2\n3\n4\n5\n' >/f; mapfile -t m </f; echo "s:$? ${#m[@]}"` (limit for `read`, recoverable status 1 for `mapfile`).
54. `l6a/mapfile-basic`: `printf 'a\nb\r\n\nc' >/f; mapfile </f; declare -p MAPFILE; mapfile -t arr </f; declare -p arr; readarray -t -n 2 r2 </f; declare -p r2; mapfile -t -s 1 -n 2 r3 </f; declare -p r3; printf 'x\0y\0' >/z; mapfile -d '' -t z </z; declare -p z; mapfile -d ab -t m <<< 'xaby'; declare -p m; printf 'p\0q\nr\n' >/nul; mapfile -t nn </nul; declare -p nn` (runs at the later of L6a-1 and L6a-4).
55. `l6a/mapfile-origin-quirks`: `a=(0 1 2); mapfile -O 2 -t a <<< $'x\ny'; declare -p a; b=(0 1); mapfile -O 0 -t b <<< 'z'; declare -p b; mapfile -tn1 c <<< $'1\n2'; declare -p c; mapfile -t -n -1 d < <(printf 'u\nv'); declare -p d; cb(){ echo CB; }; mapfile -C cb -c 1 -t e <<< $'1\n2'; declare -p e; exec 3</dev/null; mapfile -u 3 -t f <<< 'stdin'; declare -p f; mapfile -t -- g <<< 'gg'; declare -p g; mapfile -n x -t h <<< 'hh'; declare -p h`.
56. `l6a/mapfile-errors`: steps `mapfile 1x <<< v; echo s:$?; mapfile -O -1 a <<< v; echo s:$?; declare -A m; mapfile -t m <<< 'v'; declare -p m; s=str; mapfile -t s <<< 'w'; declare -p s; mapfile d </; echo d:$?` and `readonly -a RA=(1); mapfile RA <<< v; echo unreachable`.
57. `l6a/mapfile-consumes-all`: `printf '1\n2\n3\n' >/f; { mapfile -n1 -t a; read b; } </f; echo "${a[*]}|$b"; printf 'x\ny\n' | { mapfile -t p; echo "${#p[@]}"; }`.

### Group D — Slice L6a-5 (`eval`/`source` rows, coverage, child fibers: 3 cases, plus L5 case 77)
58. `l6a/eval-source-rows`: `files: { "/s.sh": "echo \"s:$#:$1\"\n", "/d/k": "" }`, `eval -; echo e:$?; eval echo -x; source -- /s.sh a; source -x; echo x:$?; source /d; echo d:$?; . /s.sh b; source(){ echo F; }; source /s.sh c; eval(){ echo FE; }; eval echo real`.
59. `l6a/coverage-builtin-hits`: `capture: { coverage: true }`, `declare a=1; typeset b=2; f(){ local c=3; }; f; readonly d=4; export e=5; unset a; eval :; source /dev/null; . /dev/null; exec 3>/dev/null; command true; builtin true; read r <<< x; mapfile m <<< y; readarray n <<< z` — the `bash:builtin:*` sequence of the 15 names.
60. `l6a/ctx-exec-builtins`: harness-level case (L10a custom-command fixture, or `test/l6a-reentrancy.test.mjs` with the reference output recorded once by Room 1, as `l5/ctx-exec-state`): a custom command `nested` runs `ctx.exec('declare -p v lv 2>&1; command -v fn; echo s:$?; export -p; read -r line; echo "line=$line"', { stdin: "child-in\n" })` from inside `fn(){ local lv=L; nested; }; v=V; export X=1; fn <<< parent-in` — locals arrive as plain values, functions do not, `read` reads the child's stdin.
- `l5/dispatch-command-builtin` (L5 case 77) leaves its `pending-l6a` exclusion here.

### Group E — Expected divergences (only if §9 decides "diverge")
61. `l6a/div-unset-function` (row 1, Q-U1): `f(){ echo F; }; f=1; unset f; f; x(){ echo X; }; unset x; x 2>/dev/null; echo s:$?` — GNU bash: `F` (the variable went, the function stays), then `s:127` (no variable `x`, so the function goes).
62. `l6a/div-exec-ends-shell` (row 2, Q-X1): steps `exec echo hi; echo after` (prints `hi`, exit 0), `( exec printf sub; echo no ); echo " back:$?"` (`sub back:0`), `exec false; echo no` (exit 1), `exec nosuch; echo no` (`bash: nosuch: command not found`, exit 127), and `trap 'echo bye' EXIT; exec echo hi; echo no` (prints `hi` only: the `EXIT` trap does **not** run, exit 0).
63. `l6a/div-mapfile-u` (row 3, Q-M1): `printf 'a\nb\n' >/f; exec 3</f; mapfile -t -u 3 x <<< 'stdin'; declare -p x; read -u 3 y; echo "[$y]"` — `x=([0]="a" [1]="b")`, `[]`.

### Group F — Cases added after review (64–69; numbers stable, slices in §6.0)
64. `l6a/array-index-growth` (L6a-1): `declare a[999999999]=x; a[4000000000]=y; a+=(z); declare -p a; echo "${#a[@]}|${!a[*]}"; i[2**40]=v; declare -p i; b[9007199254740991]=m; echo "${!b[*]}"` — sparse storage and the index rule of §5.12.1.
65. `l6a/array-index-unset-mapfile` (L6a-5): `a[4000000000]=y; a[1]=w; unset 'a[4000000000]'; declare -p a; mapfile -t -O 4000000000 d <<< $'m\nn'; echo "${!d[*]}"; mapfile -O 9007199254740992 e <<< z; echo s:$?; read 'a[1]' <<< q; echo r:$?`.
66. `l6a/exec-write-error-prefix` (L6a-3): `( exec printf 'x\n' >&-; echo "s:$?" >&2 ); echo after` — the `printf: write error: Bad file descriptor` row of §5.6 item 2 (no `bash: ` prefix).
67. `l6a/source-sourcepath` (L6a-5): `files: { "/lib/s.sh": "echo from-lib\n" }`, `shopt -u sourcepath; PATH=/lib:$PATH; source s.sh; echo s:$?; shopt sourcepath; echo q:$?` — §5.9 item 4.
68. `l6a/path-user-script` (L6a-3): `files: { "/u/tool": { "content": "echo tool-ran:$1\n", "mode": 493 }, "/u/plain": "echo no\n" }`, `PATH=/u:$PATH; command -v tool; echo v:$?; command tool a; echo c:$?; tool b; /u/plain; echo p:$?; command -V tool; echo V:$?; exec tool c; echo e:$?` — §5.6 item 6 and §5.7 item 6.
69. `l6a/read-timeout-fd` (L6a-4): `printf 'f1\nf2\nf3\n' >/f; exec 3</f; read -t 0 -u 3 a; echo "s:$? [$a]"; read -t 1 -u 3 b; echo "s:$? [$b]"; read -t 0 -u 9; echo u9:$?; read -t 1 -u 9 c; echo s9:$?; read -t -0.5 -u 3 d; echo n:$?; read -u 3 e; echo "[$e]"` — `-t` combined with `-u` (§5.10.5 item 1).

---

## 7. Executable exit gates

Every slice passes `make check`, gates 1, 2, 8 and 10, and the parts of gates 3–7 for the features it lands; L6a-5 passes all ten gates over the whole lot before the lot closes.

1. **Repo and zero-dependency gates (`G1`–`G8`, `K1`, `make check`).** `wasm32-wasip2` release build with zero warnings and zero imports; `wasm-tools component wit` equals `wit/sentropic-bash.wit`; `Cargo.lock` lists one crate; zero `.py`; zero attribution trailers; `git diff --stat main -- host wit tools harness` is empty.
2. **Parity gate (`test/parity/l6a.test.mjs`).** Replays every `test/cases/l6a/*.case.json` against `sentropic-adapter.mjs` with `exclusions.json`: `failed === 0`, `notCovered === 0`, `passed === recorded - excluded`, and `excluded` lists only the `pending-l6a-N` entries of §6.0 for slices not yet merged. At L6a-4 the L5 case 37 and at L6a-5 the L5 case 77 leave the exclusion list and pass in `test/parity/l5.test.mjs`. Group E cases are asserted directly on `@sentropic/bash`. The `l1d`, `l2`, `l3`, `l4`, `l5`, `l7a`, `l8a`, `l8b`, `l10a`, `la1` suites stay at 100 %. **Option and error coverage:** a table in `test/parity/l6a.test.mjs` maps every option row and every error row of §5.1–§5.11 to the case id that exercises it; the test fails when a row has no case.
3. **Coverage gate (`test/l6a-coverage.test.mjs`).** `bash:builtin:<name>` is hit for `declare`, `typeset`, `local`, `readonly`, `export`, `unset`, `eval`, `source`, `.`, `exec`, `command`, `builtin`, `read`, `mapfile`, `readarray`; for every case with `capture.coverage`, the hit **sequence** equals the snapshot (both words of `command echo`, `builtin true`, `exec f` hit, L5 §5.13 item 2); nothing is emitted when coverage capture is off.
4. **Caps and resilience gate (`test/l6a-caps.test.mjs`), grown per slice.** Each limit is triggered on one `Bash` instance and asserts `exitCode`, `limitName` (for limit results), the exact diagnostic of §5.12, zero Wasm traps, then `await bash.exec("echo alive")` on the same instance returns `alive\n`, exit 0:
   - L6a-1: array literals over `maxArrayElements` through `declare`, `local`, `readonly`; `declare s+=...` past `maxStringLength`; `declare a[2**62]=x` and `a[4000000000]=y` in `micro` cost no more `live` bytes than `a[1]=x` (within 64 B), and 1 001 distinct huge indices under `maxArrayElements: 1000` end with the `maxArrayElements` limit result (§5.12.1); `declare -p` of a 100 000-element array under `maxOutputSize` 64 KiB; `declare -p` with no operand over 10 000 variables in `micro` ends with a limit result (`maxOutputSize` or `maxLiveBytes`), never a Wasm OOM;
   - L6a-2: `local`, `readonly` and `export` listings over `maxOutputSize`; `export s+=...` past `maxStringLength` ends with the L4 limit result before growth (§9 S-E1);
   - L6a-3: `f(){ exec f; }; f` and `f(){ command f; }`-style recursion through a wrapper hit `maxCallDepth`; the `maxCommandCount` charging of case 38; `builtin`/`command` nested 1 000 deep in one word list (`command command ... true`) is a loop, not a trap;
   - L6a-4: a `read` line over `maxStringLength` from a file, from a pipe and from a here-document; `read -a` over `maxArrayElements`; a `mapfile` line over `maxStringLength` (limit) and `mapfile` over `maxArrayElements` (L4 limit result, the target array unchanged, §9 S-A1); `mapfile -O 4000000000` stores sparse elements and `mapfile -O 9007199254740992` gives `invalid array origin` (§5.12.1); `while read l; do :; done` over `maxLoopIterations`; a 1 MiB `mapfile` in `micro` charges `maxWorkUnits` per line;
   - L6a-5: none new; the earlier tests run at the final merge.
5. **D4 re-entrancy gate (`test/l6a-reentrancy.test.mjs`, L6a-4 and L6a-5).** Two overlapping execs on one `Bash`, interleaving at a custom command that sleeps, each `read` their own stdin line by line, `declare -p` their own variables and `unset` the same name: outputs, variables and offsets never cross. The child of `ctx.exec` (case 60) sees what L5 §5.13 item 7 says and reads its own stdin. A stale `resume` while a `read` waits on a host-mount `FsBatch` returns `stale-epoch` and leaves the fiber state unchanged (S5).
6. **Security gate (`test/l6a-security.test.mjs`, grown per slice).** S2: with no grants, a recording driver sees zero host calls for scripts using every L6a builtin on VFS files; a source scan asserts that `HostReq` gained no variant and that no L6a module names a process, spawn or exec request (§5.6 item 6). **User-script test** (L6a-3): with an executable VFS file `/u/tool` on `PATH`, `exec tool`, `command tool`, `exec /u/tool` and `builtin echo` run inside the kernel, the recording driver sees zero host calls, and the same script on a read-only host mount issues only `FsBatch` reads and stats of paths under the mount root (S2, S7); a user script whose first line is `#!/usr/bin/python3` still runs as shell text in the kernel, and a user script that runs itself ends with the `maxSourceDepth` limit result, never a trap. S3: the fuzz corpus of gate 9 and 1 000-deep `command`/`builtin`/`exec` chains produce zero traps. S4: `mapfile` and `declare -p` growth in `micro` ends with `limitName === "maxLiveBytes"` or the named limit, never a Wasm OOM. S10: `__proto__`, `constructor`, `toString` as variable names, array keys, `read` targets and `mapfile` array names behave as ordinary names and `Object.getPrototypeOf(res.env) === null`. S11: `read -t 1` and `read -t 0` give identical results under two different virtual-clock and trace-clock sequences.
7. **Per-builtin performance gate (`test/l6a-perf.test.mjs`, L6a-5; each slice reports its own rows earlier).** Release Wasm, 3 warm-up runs, median of 5:
   - `while read -r l; do :; done < f` over 1 000 lines: `<= 25 ms`;
   - `mapfile -t a < f` over 10 000 lines: `<= 15 ms`;
   - 1 000 `declare -p x >/dev/null` on a scalar: `<= 20 ms`;
   - one `declare -p a >/dev/null` of a 10 000-element array: `<= 15 ms`;
   - 1 000 `command -v cd >/dev/null`: `<= 20 ms`;
   - 1 000 `unset x; x=1`: `<= 15 ms`;
   - EVOL M3 1 000-iteration `echo` loop: no regression above the Annex H noise rule against `main`.
   - **Calibration.** Same scale as `spec/lots/L5.md` §7 gate 7 (20–40 µs per construct against the Annex H M3 reference cost of 7.4 µs per loop turn in just-bash 3.6.0). Each PR reports the median of its rows and, on the same machine, the just-bash 3.6.0 median of the same script (L10a bench harness); a ceiling the first measurement exceeds is not raised by the builder.
   - **Merge rule (as L4 gate 5 and L5 gate 7).** Every row must finish within its ceiling for the slice that lands the construct and at the L6a-5 merge. A median over its ceiling **blocks the merge**, unless the conductor records a written exception in the lane report with both medians (ours and just-bash 3.6.0 on the same machine) and the new ceiling; without that record the slice does not merge.
8. **Native unit gate (`cargo test --lib`, with and without `test-commands`).** At least **100** new tests across `kernel/src/fiber/` (25 in L6a-1, 15 in L6a-2, 25 in L6a-3, 25 in L6a-4, 10 in L6a-5): every `OptPolicy` of §4.2 against its option rows, every formatter of §4.3 on control bytes and quotes, `read` splitting tables, `DECLARED` visibility.
9. **Deterministic fuzz gate (`test/l6a-fuzz.test.mjs` + native, L6a-5).** Seed `0x5345_4E54_4C36_4146`; at least **1 500** grammar-combined and byte-mutated scripts mixing the twelve builtins with option words drawn from a table holding every option letter of §5, invalid letters, `--`, `+x`, values with control bytes, `IFS` variants, here-strings with backslashes and NUL-delimited input. Each script runs with `maxWorkUnits: 200 000`, `maxCommandCount: 2 000`, `maxCallDepth: 50`, `maxSourceDepth: 20`, `maxLoopIterations: 1 000`, `maxArrayElements: 1 000`; per script it ends with a completed or limit result, zero traps, panics and hangs, and `exec("echo ok")` succeeds after it. Wall time is reported, backstop `< 60 000 ms` for the corpus.
10. **Size and startup gate (§8).** At every slice merge: `M6-wasm` within the slice share of §8.2, the five JS budgets equal to `main`, and `M1`, `M2`, `M3a` from **at least 3 back-to-back pairs** under the protocol of `spec/lots/L5.md` §7 gate 10: the median of pair medians must give `M1 <= 25.0 ms`, `M2 <= 0.20 ms`, `M3a <= 0.070 ms`, with no metric regressing against `main` beyond the Annex H noise rule.

---

## 8. Size, startup and the points the builder reports

### 8.1 Baseline
| Metric | Budget | Last measurement | Source |
|---|---:|---:|---|
| `M6-wasm` loader core raw / gzip (B) | 1 500 000 / 700 000 | 768 596 / 299 426 with `wasm-opt` (`--no-inline=* -Oz`, Binaryen 132) | `plan/reports/GATE_L2.md`, wasm-opt section, `main` `06489b5` |
| `M1` median (ms) | 25.0 | 23.555 (p95 26.110) with `wasm-opt`; 24.039 unoptimized | same |
| `M2` / `M3a` (ms) | 0.20 / 0.070 | 0.14306 / 0.04954 | same |
| `B_cold` / `B_total` / `T` (B) | 58 000 / 83 000 / 113 000 | 57 958 / 82 117 / 111 223 | same; **L6a adds 0 B** |

That measurement predates L4-3 (about +52 KB of unoptimized core) and L5 (cap `+78 000` to `+100 000` B raw, `spec/lots/L5.md` §8.2). `wasm-opt` cut the raw core by 13.8 % but `M1` by only about 0.5 ms: the measured slope of `spec/lots/L5.md` §8.1 (about **0.86 ms per 100 KB** of unoptimized core) still applies to new code, about **1.0 ms per 100 KB** of optimized core. If L5 lands at its cap, `M1` on `main` at L6a entry is estimated at 24.5–25.0 ms: L6a may have **0.0–0.5 ms** of headroom.

### 8.2 Size budget per slice
- **Entry measurement (conductor, before L6a-1 branches).** `main` after L5 is measured under the gate 10 protocol; the headroom `H = 25.0 - M1` (median of pair medians) fixes the L6a cap at `min(40 000 B, H / 1.0 ms per 100 KB)` raw optimized core and `<= 14 000 B` gzip. With `H >= 0.4 ms` the full cap applies.
- **Provisional cap (full):** `<= +40 000 B` raw optimized core, `<= +14 000 B` gzip, split by the "Share" column of the table below.
- **Per-slice estimate.** Unit costs are estimates for optimized core, to be replaced by the measured per-function deltas of §8.3: about **60 B per option-table row** (`OptSpec` data plus its arm in the interpreting code), about **1.2 KB per builtin entry point** (operand loop, identifier and readonly checks, status handling, outlined), about **350 B per distinct diagnostic** (static fragments plus its `diag` call), and fixed costs for shared machinery (the L5 trap subset, three options plus a table, was estimated at 8 KB; the formatter set and the line reader are of the same kind).

| Slice | Builtins (entry points) | Option rows | Diagnostics | Shared machinery | Estimate | Share |
|---|---:|---:|---:|---|---:|---:|
| L6a-1 | 1 (`declare`/`typeset`) | 22 | 8 | parser 2.5 KB, formatter set 3.5 KB, `declare -p`/bare/`-f`/`-F` listings 2.5 KB | about 11.5 KB | `<= 12 KB` |
| L6a-2 | 3 (`local`, `readonly`, `export`) | 12 | 5 | three listings on the formatter 1.5 KB | about 7 KB | `<= 7 KB` |
| L6a-3 | 4 (`unset`, `exec`, `command`, `builtin`) | 9 | 9 | describer 2.5 KB, `Bypass` re-dispatch 1 KB, element unset 1 KB | about 12 KB | `<= 12 KB` (Q-X1 and Q-U1 add under 0.6 KB) |
| L6a-4 | 2 (`read`, `mapfile`/`readarray`) | 17 | 9 | line reader 2.5 KB, `read` splitter 2 KB | about 10 KB | `<= 10 KB` (Q-M1 adds under 0.5 KB) |
| L6a-5 | — | 2 | 2 | `eval`/`source` rows | about 1 KB | `<= 2 KB` |
| **Total** | 10 entry points | 62 | 33 | | **about 41.5 KB** | cap 40 KB raw + recovery below |

  The estimate exceeds the full cap by about 1.5 KB: the review of L6a-1 compares its measured size with the 11.5 KB estimate and, if the unit costs hold, L6a-5 recovers the difference by the first triage item below or the conductor records the overrun with the `M1` numbers (gate 10 binds regardless).
- **If `H < 0.4 ms`** the cap is `min(40 KB, H / 1.0 ms per 100 KB)`, so between 20 and 40 KB; below 20 KB (`H < 0.2 ms`) L6a does not branch until the owner answers Q-P1 (§9). Under a reduced cap the conductor defers features in this **triage order** until the estimate fits (first deferred first; each keeps its oracle cases excluded as `pending-l6a-deferred` until headroom returns). The order defers the least-used surfaces first and never a limit, a security rule, or a mechanism another slice needs:

| Rank | Deferred surface | Saves | Lot estimate after |
|---:|---|---:|---:|
| 1 | `declare -f` / `-F` listings (§5.1.5) | 0.8 KB | 40.7 KB |
| 2 | `declare -p` without operands and its filters; bare `declare`, `declare -a` / `-A` listings (§5.1.3 item 5, §5.1.4) | 2.5 KB | 38.2 KB |
| 3 | `command -V` text forms (§5.7 item 4; `-v` stays) | 1.0 KB | 37.2 KB |
| 4 | `readonly` and `export` listings (§5.3 item 4, §5.4 item 5) | 1.5 KB | 35.7 KB |
| 5 | `mapfile` `-O`, `-s`, multi-byte `-d` (§5.11) | 1.2 KB | 34.5 KB |
| 6 | `read -N`, and `-n` with backslash handling (§5.10.1) | 1.0 KB | 33.5 KB |
| 7 | the Group E divergences (Q-X1, Q-U1, Q-M1 kept at parity) | 1.0 KB | 32.5 KB |
| 8 | the rest of `mapfile`/`readarray` (the builtins keep `command not found`) | 3.5 KB | 29.0 KB |
| 9 | `exec cmd` and `builtin` (`exec` without a command word stays as L5 ships it) | 2.5 KB | 26.5 KB |

  With every row deferred the lot is still about 26.5 KB: a cap between 20 and 26.5 KB therefore also waits for Q-P1, and the deferred rows return in this order, last deferred first, as soon as a measurement frees headroom.
- A slice over its share recovers the excess before review or carries a written justification that the remaining slices absorb it; the lot total never exceeds the cap, and `M1` (gate 10) binds regardless of size.
- Size discipline (checked in review), in addition to `spec/lots/L5.md` §8.2 rules 1–6 (no `core::fmt`, no closure generics, builtin ids, outlined cold arms, reuse, no eager allocation):
  1. One table-driven option parser (§4.2) for the twelve builtins; per-builtin code interprets `Parsed` only.
  2. One formatter set (§4.3) shared by `declare -p`, `export -p`, `readonly`, `local`, and later by `set` and L6b; one describer (§4.4) shared later by `type`.
  3. `read` splitting reuses the `IFS` classification of `split.rs`; the line reader is the only input loop of `read` and `mapfile`.
  4. Listings are built into one buffer and written once; diagnostics use the L5 `diag(&[&[u8]])` helper.
  5. Wrappers (`exec cmd`, `command`, `builtin`) re-enter dispatch with a `Bypass` value; no copied dispatch code.

### 8.3 Measurement protocol per slice
As `spec/lots/L5.md` §8.3: raw and level-9 gzip bytes of the optimized loader core against `main` built on the same machine; at least 3 back-to-back `node tools/measure-l2.mjs` pairs; the 20 largest per-function deltas from an unstripped build (script kept under `tmp/`, not committed); if `M1 > 25.0 ms` after the §8.2 levers, the slice does not merge and the conductor takes the numbers to the owner.

### 8.4 Points the builder confirms in each PR and in the lane report
1. Slice diffstat `<= 1 500` and every commit `<= 150` lines.
2. Zero-recursion audit: wrapper re-dispatch, listings over arrays and namerefs, the line reader; measured Wasm stack at 1 000-deep wrapper chains.
3. Limit table: every row of §5.12 triggered by a test with its exact diagnostic.
4. Option and error coverage table of gate 2, with the case id of every row.
5. Handoff to L6b: signatures of `parse_opts`/`OptPolicy`, the formatter set, `describe`, `read_line`, and the `DECLARED` rule.
6. Gate metrics: case counts per group, coverage identifiers, perf medians against ceilings with the just-bash medians, fuzz wall time, size and `M1` rows of §8.3.

---

## 9. Owner questions and observed quirks

Only genuine upstream-feature and performance-target decisions are asked. Each "diverge" answer becomes a `DIVERGENCES.md` row (§3.4) under the next free `V` number at registration, registered by Room 1 before the slice in the last column branches. Every other difference keeps parity under EVOL D1.

| # | Question | just-bash 3.6.0 behaviour (observed in reference, to confirm by snapshot) | Recommendation | Row (§3.4) | Slice |
|---|---|---|---|---|---|
| Q-X1 | Should `exec cmd args` end the current shell? | The reference has no process to replace: `exec cmd` runs `cmd` like a plain command and the script **continues** (unverified: read from code, which labels this path a stub; the reference's own `exec cmd` tests are skipped); `exec nosuch` prints `command not found`, 127, and continues (§5.6) | **Diverge to GNU bash**: once `cmd` returns, unwind like `exit <status>` but **without running the `EXIT` trap** (GNU bash replaces the process image, so no trap fires); no host process in any case. Scripts that end with `exec "$@"` or `exec cmd` then stop as written instead of running the lines after it. Cost under 1 KB (reuses the `exit` unwinder with the trap step skipped) | row 2, `upstream-defect`; case 62 | L6a-3 |
| Q-U1 | Should `unset NAME` (no `-f`) also delete the function `NAME`? | Yes: default mode deletes the variable **and** any function of that name, so `f=1; unset f` silently removes function `f` (§5.5 item 6) | **Diverge to GNU bash**: remove the variable; remove the function only when no variable of that name exists. Silent loss of a function is a correctness hazard for agents; cost negligible | row 1, `upstream-defect`; case 61 | L6a-3 |
| Q-M1 | Should `mapfile -u FD` read fd `FD`? | `-u`, `-C` and `-c` and their values are swallowed: `-u 3` still reads stdin, and the callback never runs (§5.11) | **Diverge for `-u` only**: read through the L5 fd table like `read -u` (the reader exists, cost under 1 KB). Keep `-C`/`-c` accepted and ignored (parity): a callback adds a re-entrant command path for little use | row 3, `upstream-defect`; case 63 | L6a-4 |
| Q-F1 | Should `declare -f` print function bodies? | No source is stored: `declare -f` prints `name ()`, `{`, `    # function body`, `}` per function, and `declare -f name` prints nothing (§5.1.5) | **Parity.** A function printer is a full AST pretty-printer (an estimated 15–25 KB of core, about 0.2 ms of `M1`), above the L6a share; revisit after v1 if agents need it | none (a fifth row if the owner asks for bodies) | L6a-1 |
| Q-P1 | What happens if `M1` headroom at L6a entry gives a cap under the 26.5 KB triage floor (`H` under about 0.27 ms, §8.2)? | Not applicable (`M1` 118.8 ms in the reference) | **Keep `M1 <= 25.0 ms`** and run a size-recovery lane on `main` before L6a-1 branches (outline remaining cold arms, replace `core::fmt` in `Fiber::end_fail` and other diagnostics with the `diag` helper, measure under gate 10); raise the budget only if that lane cannot free 0.4 ms | none | before L6a-1 |

### 9.2 `sandbox` rows to confirm (confirm-only)
These two rows follow from S3/S4 and the existing L4 limit rules; the conductor recommends them and the owner only confirms them under D23 (the divergence list is closed and owner-approved). Each becomes a `DIVERGENCES.md` row (§3.4 rows 4–5) once confirmed; if the owner refuses, the kernel reproduces the reference behaviour shown.

| # | Surface | just-bash 3.6.0 behaviour (observed in reference, to confirm by snapshot) | Recommendation | Row (§3.4) | Slice |
|---|---|---|---|---|---|
| S-A1 | `mapfile` over `maxArrayElements` | `mapfile: array element limit exceeded (N)`, status 1, the script continues; the lines are collected first, so the array is unchanged (unverified) | **Confirm the limit result** (S3: limits are results): the L4 result `bash: array element limit exceeded (N)`, exit 126, `limitName "maxArrayElements"`, the check made before the first element is stored, the array unchanged (§5.11 item 6). This matches `a=(...)` and `read -a`, which already end with that result in the reference | row 4, `sandbox`; case 53 | L6a-4 |
| S-E1 | `export name+=value` past `maxStringLength` | No length check on this path: the append succeeds whatever its size (unverified) | **Confirm the check**: the same L4 `maxStringLength` limit result as `declare`/`local`/`readonly` `+=`, before the string grows (S4: budgets bind before the memory ceiling); not recordable as an oracle case, caps test only (§5.4 item 7) | row 5, `sandbox`; no case | L6a-2 |

### 9.3 Observed quirks reproduced as parity
Each is plain parity under EVOL D1, observed in reference and to confirm by snapshot: readonly assignment fatal in every declaration builtin, `read` and `mapfile` (§5.1.6, §5.10.2, §5.11); `declare` options recognised after operands and the `typeset` word in its diagnostics (§5.1.1, §5.1.6); `-i -l -u` not applied to array literals (§5.1.2); `declare -p` showing only `-a` for arrays and the associative form without a trailing space (§5.1.3); `local` ignoring most letters and listing raw values (§5.2); `readonly` dropping unknown options and skipping the identifier check (§5.3); `export name` creating an empty value and rejecting `-f` as an identifier (§5.4); `unset` without `-n` or `--`, and negative indices counting among set elements (§5.5); `exec -a/-c/-l` as commands (§5.6); `command` ignoring unknown letters and `-v` returning 1 on any miss (§5.7); `builtin -x` as a non-builtin name (§5.8); `source DIR` reporting `No such file or directory` (§5.9); `read` with no invalid-option diagnostic, `-p` never printed, `-t 0` clearing variables, explicit `read REPLY` not trimmed, multi-byte `-d` never matching, byte counts for `-n`/`-N` (§5.10); `mapfile` without bundling, `-O 0` clearing, consuming all input, and a the `-C` callback never running (§5.11).
