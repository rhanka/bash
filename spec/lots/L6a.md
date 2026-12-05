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
fn fd_read(&mut self, fd: u32, want: ReadWant) -> Result<ReadPoll, Fail>; // L6a-3 consumer
fn fd_write(&mut self, fd: u32, bytes: &[u8]) -> Result<(), Fail>;
// L5 program stack: push ProgEnd(Eval | Source), runtime parse, maxSourceDepth (§4.3, §5.9).
// L5 builtin id table: one u8 per builtin name, group, owning lot (§5.13 item 3, §8.2 rule 3).
// L4: ArrayStore { arrays, attrs }, VarAttrs (6 of 8 bits used), apply_var_attrs, syntax::identifier,
//     split.rs (IFS), expand::number. L1d: hit_coverage. limits: I_ARRAY_ELEMENTS, I_STRING_LENGTH,
//     I_INPUT_BYTES, I_OUTPUT_SIZE, I_COMMAND_COUNT, I_WORK_UNITS, I_LIVE_BYTES.
```
The exact L5 signatures are the ones L5 reports in its lane report (§8.4 item 4); the names above are the L5 spec names. `ReadWant` and `ReadPoll` are defined by L6a-3 (§4.5) if L5 exposes only a byte-level `fd_read`.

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
1. **Limit results (exit 126):** `StringLengthIn(&'static [u8])` for `read`/`mapfile` lines (§5.12 texts, `limit_name "maxStringLength"`); the existing `Elements` (`bash: array element limit exceeded (N)`), `Output`, `Work`, `CommandCount`, `Mem`.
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
| `-A` | associative array; wins over `-a` when both are given, silently | ref-test / unverified |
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
| `+r`, `+i`, `+f`, `+F` | accepted, no effect; `+r` therefore never removes readonly | ref-test (`+r`) |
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
| invalid name (`1x=2`, `a-b`, `a[1]` without `=`) | ``bash: typeset: `1x': not a valid identifier`` (name part only, without `=value`) | 1 | recoverable, later operands still processed | ref-test (status) |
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
7. `name+=value` appends without the `maxStringLength` check the other declaration builtins apply *(quirk, unverified)*; the kernel keeps the check (§3.4 row 4, `sandbox`, conductor decision under S3 and S4).

### 5.5 `unset` (L6a-2; cell-stack interplay from `spec/lots/L5.md` §5.2 item 7)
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

### 5.6 `exec` with a command word (L6a-2; without one: `spec/lots/L5.md` §5.10.5)
1. `exec` with no word, or with `--` as its **first** word, keeps the L5 persistent-redirection behaviour, including `exec -- echo hi` printing nothing *(quirk, L5)*.
2. `exec cmd args`: `cmd` is dispatched again from the builtin step of `spec/lots/L5.md` §5.13 item 2 with `Bypass::None`, so `exec f` calls function `f` and builtins run as builtins. Prefix assignments are visible to `cmd` (ref-test). The redirections written on the `exec` command use the **persistent** policy and stay in effect afterwards (unverified, L5 §5.10.5 last sentence). A write error inside `cmd` is reported without the `bash: ` prefix (`printf: write error: Bad file descriptor`, ref-test).
3. **The shell is not replaced and does not end**: once `cmd` returns, `$?` is its status and the next command runs *(quirk, unverified; GNU bash ends the shell; Q-X1)*.
4. `exec -a name cmd`, `exec -c cmd`, `exec -l cmd`: the reference has no `exec` options, so the option word is the command: `bash: -a: command not found`, status 127, recoverable *(quirk, unverified)*.
5. `exec nosuch`: `bash: nosuch: command not found`, status 127, recoverable *(quirk, unverified; GNU bash exits a non-interactive shell)*.
6. **Sandbox rule.** `exec` never asks the host for a process and never replaces the kernel instance; resolution stops at kernel builtins, functions, kernel commands, custom commands and their path stubs, or a sandbox script run by the kernel.

### 5.7 `command` (L6a-2)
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
| name with `/`, an executable non-directory | the name as given | `p is p` | ref-test (`-v`) |
| registered command | the first `PATH` directory holding its executable stub, joined as `dir/name`, else `/usr/bin/name` | `name is dir/name` | ref-test |
| not found, or empty name | nothing | stderr `name: not found` (no `bash: ` prefix) | ref-test |

5. Status of `-v`/`-V`: 0 when every operand was found, else 1 *(quirk: GNU bash returns the status of the last operand)*; ref-test.
6. An executable user script on `PATH` that is not a registered command is reported as not found by `command -v` *(quirk, unverified)*.

### 5.8 `builtin` (L6a-2)
1. `builtin` and `builtin --` give status 0 (ref-test).
2. `builtin name args`: `name` must be one of the 59 builtin names of the L5 id table; otherwise `bash: builtin: NAME: not a shell builtin`, status 1 (ref-test). `builtin -x` gives the same message with `-x` (no option diagnostic, unverified).
3. A listed name runs with functions skipped (`Bypass::Functions`) (ref-test). A listed name without a shell handler (`echo`, `printf`, `pwd`, `kill`, `jobs`, ...) continues to the registered-command lookup, and `bash: NAME: command not found`, status 127, when no command is registered (unverified). `builtin trap` follows the L5 trap subset (L5 §3.4 row 1).

### 5.9 `eval` and `source` rows not owned by L5 (L6a-4)
L5 owns `eval` joining, `--`, `-x` (invalid option and usage), parse errors and flow (`spec/lots/L5.md` §5.9.1), and `source` lookup, missing file, no argument, parse error, positionals, `return` and depth (§5.9.2–§5.9.3). L6a adds the remaining rows:
1. `eval -` runs a command named `-`: `bash: -: command not found`, status 127 (ref-test). Only the first word is checked for an option: `eval echo -x` prints `-x`.
2. `source` strips only a leading `--` (ref-test); any other word starting with `-` is a file name: `source -x` gives `bash: -x: No such file or directory`, status 1 (unverified).
3. `source DIR` on a directory: `bash: DIR: No such file or directory`, status 1 *(quirk: GNU says `is a directory`; ref-test)*. `. ` with no argument uses the word `source` in its message (L5) (unverified for `.`).
4. `shopt sourcepath` is not consulted (always on) (unverified).
5. `eval`, `source` and `.` are pre-function builtins (`source(){ ...; }; source f` runs the file), and `eval` is pre-function only in posix mode (L5 §5.13 item 2).

### 5.10 `read` (L6a-3)

#### 5.10.1 Options
`Scan::Anywhere` with bundling: options are recognised anywhere in the argument list; a value letter takes the rest of its word when anything follows, else the next word (`-rn1`, `-n 3`, `-rd ''`, ref-test); `--` makes every later word a name. A value letter that is the last word is ignored and `read` runs with defaults (unverified).

| Option | Effect | Basis |
|---|---|---|
| `-r` | raw: backslash is not special | ref-test |
| `-a A` | split into indexed array `A`, cleared first | ref-test |
| `-d D` | delimiter is the first byte of `D`; `-d ''` is NUL. A multi-byte `D` never matches, so `read` runs to end of input *(quirk, unverified)* | ref-test (`''`) |
| `-n N` | at most `N` units, stops at the delimiter; `IFS` splitting and backslash processing apply | ref-test |
| `-N N` | exactly `N` units; ignores the delimiter; no splitting, no backslash processing; the value goes to the first name, or to `REPLY` when no name is given, even with `-a` | ref-test |
| `-p P` | accepted; the prompt is **never printed** (stdout and stderr stay empty) | ref-test |
| `-t T` | §5.10.5 | ref-test |
| `-u FD` | read from fd `FD` of the L5 fd table | ref-test |
| `-s`, `-e`, `-P` | accepted, no effect (`-P` is not a bash option) | ref-test (`-s`) |
| `-i X` | ignored; it always consumes the next word when one exists, even inside a bundle (`-itext` consumes the next word) *(quirk, unverified)* | unverified |
| any other letter | skipped silently; there is **no** invalid-option diagnostic *(quirk: GNU prints `invalid option` and usage, status 2)* | unverified |

Numbers: `-n`/`-N`/`-u` take the leading decimal digits (`3abc` is 3); `-t` takes a leading decimal number with an optional fraction (non-numeric is 0).

#### 5.10.2 Errors and statuses
| Condition | stderr | Status | Fatality | Basis |
|---|---|---|---|---|
| `-n`/`-N` value not a non-negative number (`-n -1`, `-n abc`) | none | 1 | recoverable, nothing read | ref-test |
| `-t` negative other than exactly `-1` | none | 1 | recoverable | ref-test (`-0.5`) |
| `-u` value non-numeric or negative | none | 1 | recoverable | ref-test (`-3`) |
| `-u FD` not open | `bash: read: FD: invalid file descriptor: Bad file descriptor` | 1 | recoverable | ref-test |
| `-u 1`, `-u 2`, or a write-only fd | `bash: read: read error: FD: Bad file descriptor` | 1 | recoverable | unverified |
| invalid name (`1x`, `a[1]`, `-`) | ``bash: read: `NAME': not a valid identifier`` | 1 | recoverable | unverified |
| readonly target | `bash: NAME: readonly variable` | 1 | **fatal** | ref-test |
| end of input before any byte | none; every name (and `REPLY`) is set to `""`, the `-a` array is cleared | 1 | — | ref-test |
| partial last line without delimiter | none; values are assigned | 1 | — | ref-test |
| stdin redirected from a directory | none | 1 | — | ref-test |
| line over `maxStringLength`; fields over `maxArrayElements` | §5.12 | 126 | limit | ref-test / unverified |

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

### 5.11 `mapfile` / `readarray` (L6a-3)
1. **Options** (`Scan::ExactWords`, no bundling): `-d D`, `-n N`, `-O N`, `-s N`, `-t`, each a separate word with its value in the next word; `-n3` or `-tn3` are unknown words and are skipped silently *(quirk, unverified)*. Every other word starting with `-` is skipped, `--` included. The **last** non-option word is the array name (default `MAPFILE`). A value option that is the last word is skipped.

| Option | Effect | Basis |
|---|---|---|
| `-d D` | splits on the whole string `D` (multi-byte works, unlike `read`); `-d ''` splits on NUL | ref-test (`''`) / unverified |
| `-n N` | at most `N` lines; 0 means all; a negative `N` reads every delimited line and drops a final unterminated one *(quirk, unverified)* | ref-test |
| `-O N` | origin: elements are stored from index `N`; a non-zero origin keeps the existing elements, `-O 0` clears the array *(quirk: GNU keeps them; unverified)* | ref-test |
| `-s N` | skip the first `N` lines | ref-test |
| `-t` | strip the delimiter; a CR before it is kept | ref-test |
| `-u FD` | the option and its value are swallowed and stdin is still read *(quirk, unverified; Q-M1)* | unverified |
| `-C cb`, `-c q` | swallowed; the callback **never runs** *(quirk, unverified)* | unverified |

2. Non-numeric `-n`/`-s`/`-O` values are 0. Without `-t` the delimiter stays in each element, except NUL, which is never kept. Each line is cut at its first NUL byte; a trailing unterminated line is kept (ref-test).
3. **Consumption** *(quirk, unverified)*: `mapfile` consumes **all** of its stdin even with `-n`, so `{ mapfile -n1 a; read b; } <f` leaves `b` empty. Each line charges one work unit.
4. With Q-M1 answered "diverge", `-u FD` reads fd `FD` through `read_line` and advances its offset like `read -u` (§3.4 row 3).
5. An associative or scalar target raises no error (unverified; the snapshot records the state). Directory input: status 0, empty array (ref-test).

| Condition | stderr (no `bash: ` prefix unless shown) | Status | Fatality | Basis |
|---|---|---|---|---|
| invalid array name | `mapfile: NAME: not a valid identifier` | 1 | recoverable | unverified |
| negative origin | `mapfile: invalid array origin` | 1 | recoverable | ref-test |
| readonly array (checked before reading any input) | `mapfile: NAME: readonly variable` | 1 | **fatal** | unverified |
| more elements than `maxArrayElements` | `mapfile: array element limit exceeded (N)` | 1 | **recoverable** *(quirk: not a limit result)* | unverified |
| a line over `maxStringLength` | `bash: mapfile: string length limit exceeded (N bytes)` | 126 | limit | ref-test |

### 5.12 Limits and sandbox rules (all slices)
| Surface | Bound | Result when exceeded | Owner |
|---|---|---|---|
| `read` line length (bytes accumulated before the delimiter, continuations included) | `maxStringLength`, checked before each growth | `bash: read: string length limit exceeded (N bytes)`, 126, `limitName "maxStringLength"` (ref-test) | L6a-3 |
| `read -a` / `read` fields | `maxArrayElements` | `bash: array element limit exceeded (N)`, 126, `"maxArrayElements"` (unverified) | L6a-3 |
| `read`/`mapfile` total input | `maxInputBytes` where the input entered the shell (exec stdin, file snapshot, here-document: L1b, L5 §4.4); nothing new | L1b/L5 texts | — |
| `mapfile` line count | `maxArrayElements` | status 1 message of §5.11 (recoverable) | L6a-3 |
| `mapfile` line length | `maxStringLength` | `bash: mapfile: string length limit exceeded (N bytes)`, 126 | L6a-3 |
| `mapfile` work | one `maxWorkUnits` unit per line plus one per `BYTE_CHUNK` of copied bytes | L2 work text, 126 | L6a-3 |
| array literals of `declare`/`local`/`readonly` | `maxArrayElements` and `maxStringLength` of the literal bytes | `bash: array element limit exceeded (N)` / `array assignment string limit exceeded (N bytes)` (prefix to confirm by snapshot), 126 (ref-test) | L4, unchanged |
| arguments after expansion | `maxArrayElements` | `bash: expanded argument element limit exceeded (N)`, 126 (L4) | L4 |
| scalar `+=` in `declare`, `typeset`, `local`, `readonly`, `export` | `maxStringLength`, checked before growth (`export` included: §3.4 row 4) | L4 `maxStringLength` text, 126 | L6a-1 |
| listings (`declare -p`, `export -p`, `readonly`, `local`, `declare -F`) | `maxOutputSize` | L2 output text, 126; partial output as recorded by case 23 | L6a-1 |
| `eval`/`source` nesting and text | `maxSourceDepth`, `maxStringLength` | `spec/lots/L5.md` §5.9.3, §4.3 | L5 |
| `exec` without a command word | `maxFileDescriptors` | L5 §5.10.7 | L5 |
| `exec cmd`, `command cmd`, `builtin cmd` | `maxCommandCount` is charged once per simple-command node, so the re-dispatched command is not charged again (unverified, caps test of §7 gate 4); `maxCallDepth` for a wrapped function call | L2/L5 texts | L6a-2 |

Sandbox rules: no L6a builtin issues a host request other than the existing `FsBatch` (host-mount `source` and PATH stats, `read -u` on a host-mount file snapshot) (S2); `exec`, `command`, `builtin` never spawn (§5.6 item 6); `read -t` never touches a clock (§5.10.5 item 3); names such as `__proto__` stay ordinary in every listing and in `ExecResult.env` (S10).

---

