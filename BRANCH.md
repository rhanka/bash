# Feature: L5-2 `case` dispatch, `[[ ]]` evaluation, UTF-16 ordering, resumable pattern/regex expansion, `predicate.rs`

## Objective
Slice L5-2 of `spec/lots/L5.md` (§2, §4.6, §5.6, §5.7): implement `Command::Case` with GNU-style per-part pattern quoting and `[!a]`/`[]a]` brackets, complete iterative host-suspendable `Command::Conditional` (`[[ ]]`) with UTF-16 `<`/`>` ordering, resumable pattern and regex `WordEval` expansion, `=~` populating `BASH_REMATCH` under `maxArrayElements` (exit 126 over cap), limit-preserving `-eq..-ge` arithmetic fallback, `-R`, `-o`, `-v` with array subscripts, and shared unary/binary file predicates in `predicate.rs`.

## Scope / Guardrails
- Scope limited to the kernel interpreter (`kernel/src/fiber.rs`, `kernel/src/fiber/**` listed for L5-2 in §3.1), `syntax/ast.rs` + `syntax/cond.rs` (`-R` only), and `test/**`.
- Branch work in worktree `tmp/l5-2`, branch `feat/l5-2`, created from `feat/l5-1` with PR #62 merged.
- Commits <= 150 changed lines each (BRANCH.md first); no AI/agent attribution (hook + CI).
- Zero recursion; no `unsafe`; no new crate; no Python; no Docker; no network. Clean room (Room 2).
- Slice size: target <= 1 200 changed lines, cap 1 500, tests included. Core Wasm delta <= +17 KB raw / +6.4 KB gzip (§8.2).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/scope.rs`
  - `kernel/src/fiber/case.rs`
  - `kernel/src/fiber/pattern.rs`
  - `kernel/src/fiber/cond.rs`
  - `kernel/src/fiber/cond_ops.rs`
  - `kernel/src/fiber/predicate.rs`
  - `kernel/src/fiber/file_pred.rs`
  - `kernel/src/fiber/words.rs`
  - `kernel/src/fiber/param.rs`
  - `kernel/src/fiber/vars.rs`
  - `kernel/src/fiber/array.rs`
  - `kernel/src/fiber/expand.rs`
  - `kernel/src/fiber/tests.rs`
  - `kernel/src/fiber/*_tests.rs`
  - `kernel/src/fiber/syntax/ast.rs`
  - `kernel/src/fiber/syntax/cond.rs`
  - `test/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `host/**`, `wit/**`, `harness/**`, `tools/**`
  - `kernel/src/glob/**`, `kernel/src/regex/**`, `kernel/src/num/**`, `kernel/src/format/**`, `kernel/src/mem/**`, `kernel/src/fs.rs`, `kernel/src/limits.rs`, `kernel/src/shell.rs`, `kernel/src/cmd/**`, `kernel/src/glue/**`, `kernel/src/fiber/sites.rs`
  - `DIVERGENCES.md`, `test/cases/**`, `test/parity/exclusions.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/Cargo.toml`, `Cargo.lock`
- **Exception process**:
  - Declare exception ID `BR05-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- attention: Room-1 snapshots for §6 Group B (`test/cases/l5/*`) are not on this branch; Room 2 validates all L5-2 cases and Group F divergences (rows 2, 3, 10, V10) through native Rust tests and JS end-to-end tests under `test/`.
- `BR05-EX1` (conductor-approved scope exception on `kernel/src/fiber/syntax/cond.rs` beyond L5 §3.1 `-R`-only rule):
  - **Reason:** Room-1 snapshot `26-cond-parse-errors.snap.json` expects `bash: syntax error: Parse error at 1:7: unexpected argument \`<' to conditional unary operator` for `[[ -f < ]]`, whereas `parse_cond_primary` previously skipped the unary path whenever `peek_binary_op(1)` matched `<`.
  - **Impact:** Minimal diagnostic-only check in `parse_cond_primary` when a unary operator is followed by `<`/`>` before a conditional terminator; valid binary forms like `[[ -f < b ]]` and `[[ -f == -f ]]` are unchanged.
  - **Rollback:** Revert the single hunk in `kernel/src/fiber/syntax/cond.rs`.
- `kernel/src/fiber/scope.rs` (added to L5-2 `Allowed Paths`; already an L5 §3.1 allowed path): replaced the O(N^2) linear scan `frame.cells.iter().any(...)` in `declare_local` with `OrderedNames<SavedCell>` (O(log N), reusing the existing `KMap<Name, usize>` monomorphization) so S4 (`test/l5-security.test.mjs`) trips `maxLiveBytes` well before `micro`'s 10 s `maxExecutionTimeMs` on GitHub CI.
- Inherited from `feat/l5-1` — `BR07-EX1` (`kernel/src/cmd/mod.rs`, forbidden): merging `main` brought PR #62, whose `fiber/cond.rs` and `fiber/test_builtin.rs` call `kbox_unsize!`, which `#![forbid(unsafe_code)]` in `fiber.rs` rejects. A 4-line safe helper `cmd::dyn_frame` keeps the unsafe block in `cmd`. Impact: none on behaviour. Rollback: revert the helper and the call sites.
- Inherited from `feat/l5-1` — `BR07-EX2` (`test/parity/exclusions.json`, forbidden): excludes the L5 oracle case 06, whose script pipes through `env` and `sort` (a later lot). Impact: the case is not replayed until then. Rollback: drop the entry.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l5-2` and scope boundaries.
- [x] **Lot 1 — Word expansion, `-R`, and `Fail::is_limit`**
  - [x] Add `Fail::is_limit()` in `kernel/src/fiber.rs`.
  - [x] Add `CondUnaryOp::NamerefR` (`-R`) in `syntax/ast.rs` and `syntax/cond.rs`.
  - [x] Replace synchronous pattern/regex helpers in `words.rs` with resumable `WordEval` modes in `param.rs` + `words.rs`.
- [x] **Lot 2 — Shared `predicate.rs`, `case.rs`, and `cond.rs`**
  - [x] Extend `predicate.rs` with UTF-16 `cmp_utf16_bytes`, `-c`/`-O`/`-G`/`-N`/owner permissions, host-suspendable `-nt`/`-ot`/`-ef`, and arithmetic fallback parser.
  - [x] Implement `case.rs` (`Frame::Case`, `;;`/`;&`/`;;&`, GNU quoting + `[!a]`/`[]a]`, `V10` extglob cap).
  - [x] Upgrade `cond.rs` (`[[ ]]` error boundary, `extglob` `!(w)`, `==`/`!=`, `<`/`>` UTF-16, `-eq..-ge` arithmetic + fallback, `=~` + `BASH_REMATCH` under `maxArrayElements`, `-v`, `-o`, `-R`, `-nt`/`-ot`/`-ef`).
- [x] **Lot 3 — Targeted verification**
  - [x] Add >= 25 native Rust tests and JS end-to-end tests (`test/l5-case-cond.test.mjs`, `test/l5-caps.test.mjs`).
  - [x] Run targeted `cargo test` and `node --test`, clean `target/`, write commit plan and lane report.
