# Feature: L5-3a `FdTable` core, redirections, compound-command redirections, redirection-only `exec`

## Objective
Slice L5-3a of `spec/lots/L5.md` (§2, §4.4, §5.10, §5.13, §9): register divergence rows 4, 5, 9, and 12 (`V17`–`V20`) in `DIVERGENCES.md`, implement `FdTable` (`std`, `user`, `next_var_fd`) with pre-reserved zero-allocation `FdUndo`, `0..=u32::MAX - 1` fd bounds with `u32::MAX` overflow sentinel in `syntax/parser.rs`, `<`/`>`/`>>`/`>|`/`&>`/`&>>`/`<<`/`<<-`/`<<<`/`<&`/`>&`/`n>&m-`/`n>&-`, compound-command redirections on all 10 compound kinds, Step-6 redirection-only `exec` before coverage and functions, failure transactions, removal of pilot `Fail::TargetLength`, and GNU independent offsets on `>f 2>f` (`Q-R1c` Variant B).

## Scope / Guardrails
- Scope limited to `DIVERGENCES.md` (Step 1 divergence registration), the kernel interpreter files listed for L5-3a in §3.1, `test/**`, and `BRANCH.md`.
- Branch work in worktree `tmp/l5-3a`, branch `feat/l5-3a`, stacked on `feat/l5-2`.
- Commits <= 150 changed lines each; no AI/agent attribution (hook + CI).
- Zero recursion; no `unsafe`; no new crate; no Python; no Docker; no network. Clean room (Room 2).
- Slice size: target <= 1 200 changed lines, cap 1 500, tests included. Core Wasm delta <= +13 KB raw / +4.9 KB gzip (§8.2).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `DIVERGENCES.md`
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/fdtab.rs`
  - `kernel/src/fiber/fdio.rs`
  - `kernel/src/fiber/fd_sched.rs`
  - `kernel/src/fiber/redir.rs`
  - `kernel/src/fiber/redir_ops.rs`
  - `kernel/src/fiber/io.rs`
  - `kernel/src/fiber/subst.rs`
  - `kernel/src/fiber/scope.rs`
  - `kernel/src/fiber/*_tests.rs`
  - `kernel/src/fiber/syntax/ast.rs`
  - `kernel/src/fiber/syntax/parser.rs`
  - `test/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `host/**`, `wit/**`, `harness/**`, `tools/**`
  - `kernel/src/glob/**`, `kernel/src/regex/**`, `kernel/src/num/**`, `kernel/src/format/**`, `kernel/src/mem/**`, `kernel/src/fs.rs`, `kernel/src/limits.rs`, `kernel/src/shell.rs`, `kernel/src/cmd/**`, `kernel/src/glue/**`, `kernel/src/fiber/sites.rs`
  - `test/cases/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/Cargo.toml`, `Cargo.lock`, `test/parity/exclusions.json`
- **Exception process**:
  - Declare exception ID `BR05-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- attention: `feat/l5-3a` is stacked on `feat/l5-2` before PR #63 (`test/cases/l5/`) is rebased onto the stack; `test/parity/l5.test.mjs` replays `test/cases/l5/` (tags `l5-1`, `l5-2`, `l5-3a`) when present and directly asserts L5-3a Group F cases (`69a`, `69b`, `74`, `78`).
- `BR05-EX1` (conductor-approved 05/12 decide-and-trace exception on `test/parity/exclusions.json`):
  - **Reason:** Register `V17`–`V23` and tag L5-3a cases (`28`, `29`, `30`, `32`, `41`, `69a`, `69b`, `74`, `78`) under their V rows without editing Room-1 snapshot files.
  - **Impact:** Adds `V17`–`V23` to `divergences` and L5-3a case IDs to `cases` in `test/parity/exclusions.json`; no other lot's parity suite is affected.
  - **Rollback:** Revert the `test/parity/exclusions.json` entries.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline, divergences & scope**
  - [x] Register rows 4, 5, 9, and 12 (`V17`–`V20`) in `DIVERGENCES.md`.
  - [x] Declare `BRANCH.md` scope boundaries for L5-3a.
- [x] **Lot 1 — Parser fd bounds, `Fail::FdLimit`, and `FdTable` core**
  - [x] Update `syntax/ast.rs` and `syntax/parser.rs` for `0..=u32::MAX - 1` and `u32::MAX` overflow sentinel (`fd_span`).
  - [x] Replace `Fail::TargetLength` with `Fail::FdLimit(u64)` in `kernel/src/fiber.rs` and add `offset` support to `io::write_redirect`.
  - [x] Implement `kernel/src/fiber/fdtab.rs` (`FdTable`, `FdEntry`, `OutFile`, pre-reserved zero-alloc `FdUndo`, `maxFileDescriptors`).
- [x] **Lot 2 — Redirections, compound commands, and Step-6 `exec`**
  - [x] Rewrite `kernel/src/fiber/redir.rs` + `redir_ops.rs` over `FdTable` (`Scoped`/`Bare`/`Persistent`, all L5-3a operators, `/dev/*`, failure transactions, `Q-R1c` Variant B).
  - [x] Wire `FdTable`, `Frame::FdRestore`, stdin lease, host-write flush, all 10 compound kinds, and Step-6 redirection-only `exec` in `vm.rs`, `fdio.rs`, `fd_sched.rs`, `subst.rs`, `scope.rs`, and `fiber.rs`.
- [x] **Lot 3 — Targeted verification**
  - [x] Add >= 20 native Rust tests in `kernel/src/fiber/redir_tests.rs` + `redir_extra_tests.rs`, JS end-to-end tests in `test/l5-redir.test.mjs` and `test/l5-caps.test.mjs`, and `test/parity/l5.test.mjs`.
  - [x] Run targeted `cargo test` and `node --test`, clean `target/`, write commit plan and lane report.
