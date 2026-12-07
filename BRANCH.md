# Feature: L5-4 execution options, PIPESTATUS, xtrace/verbose/noexec, containment & set/shopt

## Objective
Slice L5-4 of `spec/lots/L5.md` (§2, §3, §5.8.1–§5.8.4, §5.8.6–§5.8.7, §5.11, §6, §7, §8): implement `errexit`, `pipefail` and `PIPESTATUS` (with `maxArrayElements` check), resumable `xtrace` (`PS4` expansion routed through redirected stderr), `verbose`, `noexec`, the `allexport` check, compound-body error containment (`Nounset` and `PosixFatal`), the unwind-boundary matrix (except `eval`, `source`, and `trap` frames), and complete `set` and `shopt` option surfaces, listings, and diagnostics.

## Scope / Guardrails
- Scope limited to the kernel interpreter files listed for L5-4 in §3.1, `test/**`, and `BRANCH.md`.
- Branch work in worktree `tmp/l5-4`, branch `feat/l5-4`, branched from `main`.
- Commits <= 150 changed lines each; no AI/agent attribution (hook + CI).
- Zero recursion; no `unsafe`; no new crate; no Python; no Docker; no network. Clean room (Room 2).
- Slice size: target <= 1 150 changed lines, cap 1 500, tests included. Core Wasm delta <= +13 000 B raw / +4 900 B gzip vs `main`, `echo hi` Liftoff <= 96 000 B (§8.2), initial memory 17 pages.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/opts.rs`
  - `kernel/src/fiber/shopt.rs`
  - `kernel/src/fiber/errexit.rs`
  - `kernel/src/fiber/xtrace.rs`
  - `kernel/src/fiber/array.rs`
  - `kernel/src/fiber/vars.rs`
  - `kernel/src/fiber/xform.rs`
  - `kernel/src/fiber/scope.rs`
  - `kernel/src/fiber/case.rs`
  - `kernel/src/fiber/cond_ops.rs`
  - `kernel/src/fiber/fd_sched.rs`
  - `kernel/src/fiber/redir.rs`
  - `kernel/src/fiber/subst.rs`
  - `kernel/src/fiber/words.rs`
  - `kernel/src/fiber/param.rs`
  - `kernel/src/fiber/expand.rs`
  - `kernel/src/fiber/io.rs`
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
  - `DIVERGENCES.md`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/Cargo.toml`
  - `Cargo.lock`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- None required for L5-4.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & scope**
  - [x] Declare `BRANCH.md` from `plan/BRANCH_TEMPLATE.md` for L5-4.
- [ ] **Lot 1 — `set`/`shopt` option surfaces, listings, diagnostics & `PIPESTATUS`**
  - [ ] Update `ShellOpts`/`ArrayStore` (`format_dash`, `pipestatus` fast-path, `allexport` audit).
  - [ ] Implement compact `opts.rs` (`set`, `shopt`, `PIPESTATUS` helpers, `handle_vm_fail`).
- [ ] **Lot 2 — `errexit`, `pipefail`, `verbose`, `noexec`, containment & unwind matrix**
  - [ ] Wire `errexit`, `pipefail`, `PIPESTATUS`, `verbose`, `noexec`, `Frame::BodyCatch`, and scope-bounded `Readonly`/`ParamExit`/`special_name_def` unwinds into `vm.rs`, `scope.rs`, `case.rs`, `fd_sched.rs`, `vars.rs`, `xform.rs`, `cond_ops.rs`.
- [ ] **Lot 3 — Resumable `xtrace` (`PS4` expansion through redirected stderr)**
  - [ ] Implement `xtrace.rs` (`Frame::Xtrace`, quoting rules, resumable heredoc `PS4` expansion).
  - [ ] Wire `xtrace` into `vm.rs` simple commands, bare/prefix assignments, and redirected stderr.
- [ ] **Lot 4 — Targeted verification & lane outputs**
  - [ ] Add >= 25 native unit tests (`opts_tests.rs`), enable `l5-4` & Case 24 in `test/parity/l5.test.mjs`, add Gate 4 tests in `test/l5-caps.test.mjs`, add `test/l5-options.test.mjs`.
  - [ ] Run targeted `cargo test`, `make build`, targeted `node --test`, verify 17 initial pages, Wasm delta and Liftoff cap, delete `target/`, write commit plan and lane report.
