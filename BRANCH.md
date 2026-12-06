# Feature: L5-3b `{var}` fd variables, `<>` `ReadWrite`, funcdef redirs, host-mount async reads & `B8` `restore_credit`

## Objective
Slice L5-3b of `spec/lots/L5.md` (§2, §3.3–§3.4, §4.2, §4.4, §5.10, §6, §7): register `V24`–`V26` (L5-2 rows 2, 3, 10) and `V27` (narrowed row 8) in `DIVERGENCES.md` and `test/parity/exclusions.json`; implement `{var}` fd variables (scoped, bare rollback, persistent `exec {v}>`), coherent `<>` `ReadWrite` (`RwFile`), function-definition redirections, subshell shared open-file offsets, standalone-`Stat`-first chunked host-mount reads with TOCTOU protection (`B3`), LA1-preserving read-only host-mount opens (`B1`), and the `KMap` split-bound `restore_credit` (`B8`).

## Scope / Guardrails
- Scope limited to `DIVERGENCES.md`, `test/parity/exclusions.json`, the kernel interpreter files listed for L5-3b in §3.1, `test/**`, and `BRANCH.md`.
- Branch work in worktree `tmp/l5-3b`, branch `feat/l5-3b`, branched from `main`.
- Commits <= 150 changed lines each; no AI/agent attribution (hook + CI).
- Zero recursion; no `unsafe`; no new crate; no Python; no Docker; no network. Clean room (Room 2).
- Slice size: target <= 1 050 changed lines, cap 1 500, tests included. Core Wasm delta <= +8 000 B raw / +3 000 B gzip vs `main`, `echo hi` Liftoff <= 96 000 B (§8.2).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `DIVERGENCES.md`
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/fdtab.rs`
  - `kernel/src/fiber/fdio.rs`
  - `kernel/src/fiber/fd_sched.rs`
  - `kernel/src/fiber/host_read.rs`
  - `kernel/src/fiber/redir.rs`
  - `kernel/src/fiber/redir_3b.rs`
  - `kernel/src/fiber/redir_ops.rs`
  - `kernel/src/fiber/io.rs`
  - `kernel/src/fiber/subst.rs`
  - `kernel/src/fiber/scope.rs`
  - `kernel/src/fiber/*_tests.rs`
  - `test/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `host/**`
  - `wit/**`
  - `harness/**`
  - `tools/**`
  - `kernel/src/glob/**`
  - `kernel/src/regex/**`
  - `kernel/src/num/**`
  - `kernel/src/format/**`
  - `kernel/src/mem/**`
  - `kernel/src/fs.rs`
  - `kernel/src/limits.rs`
  - `kernel/src/shell.rs`
  - `kernel/src/cmd/**`
  - `kernel/src/glue/**`
  - `kernel/src/fiber/sites.rs`
  - `test/cases/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/Cargo.toml`
  - `Cargo.lock`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Declare exception ID `BR05-EX1` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- `BR05-EX1` (conductor-scheduled 06/12 exception on `DIVERGENCES.md` and `test/parity/exclusions.json`, L5 §3.3–§3.4):
  - **Reason:** Register `V24`–`V26` (L5-2 rows 2, 3, 10 for cases `68a`, `68b`, `81`) and `V27` (narrowed row 8 for standard-fd `>>`/`&>>` on read-only host mounts), move `68a`/`68b`/`81` from direct exclusions in `test/parity/l5.test.mjs` to `test/parity/exclusions.json`, and link `l5/33-redir-readwrite` (`V17`) and `l5/79-redir-subshell-and-unlink-identity` (`V22`) without modifying Room-1 snapshot files.
  - **Impact:** Adds `V24`–`V27` to `DIVERGENCES.md` and `test/parity/exclusions.json`, and links L5-2/L5-3b cases to their registered divergence IDs; no other lot's parity suite is affected.
  - **Rollback:** Revert the `DIVERGENCES.md` and `test/parity/exclusions.json` entries.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline, divergences & scope**
  - [x] Declare `BRANCH.md` scope boundaries and `BR05-EX1` for L5-3b.
  - [x] Register `V24`–`V27` in `DIVERGENCES.md` and update `test/parity/exclusions.json` and `test/parity/l5.test.mjs`.
- [x] **Lot 1 — `B8` `KMap` split-bound `restore_credit` & function-definition redirections**
  - [x] Replace constant `4` in `scope.rs::restore_credit_bytes` with `kmap_restore_nodes_for_n`.
  - [x] Schedule function-definition redirections in `scope.rs::call_function`.
- [x] **Lot 2 — Unified `OpenFile`, `{var}` fd variables, `B3` host reads, and `B1` read-only host opens**
  - [x] Unify `Input`/`Output`/`ReadWrite` onto `KRc<OpenFile>` and add `alloc_var_fd`/`commit_vars` in `fdtab.rs` and `fdio.rs`.
  - [x] Add standalone-`Stat`-first chunked TOCTOU-safe host-mount read state machine (`host_read.rs`, `subst.rs`, `redir.rs`).
  - [x] Implement `{var}` fd variables, `<>` `ReadWrite`, readonly fatality, and `B1` read-only host open shapes in `redir.rs`, `redir_3b.rs`, `redir_ops.rs`, `fd_sched.rs`, `vm.rs`, and `fiber.rs`.
- [x] **Lot 3 — Targeted verification**
  - [x] Add >= 15 native unit tests (16 added) and JS e2e, caps, and granted-mount/TOCTOU security tests.
  - [x] Run targeted `cargo test`, `make build`, targeted `node --test`, check Wasm delta and Liftoff cap, delete `target/`, write commit plan and lane report.
