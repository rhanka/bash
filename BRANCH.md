# Fix: Wire test-commands hook into bc2 command lookup (S9 P1)

## Objective
Enable `#[cfg(feature = "test-commands")]` dispatch (`__regex`, `__glob`, and the other test-only commands) under the `bc2` engine so `l8a` and `l8b` parity suites pass on the candidate core and switched build, while keeping shipped and release cores without `test-commands` byte-identical.

## Scope / Guardrails
- Scope limited to `bc2` command lookup, `testcmd` name predicate, and focused tests.
- Work in `tmp/lane-clone`; deliver bundle `tmp/lane.bundle` for `refs/heads/feat/szbc2-p1-testcmd`.
- Atomic commits <= 150 changed lines; no AI/agent attribution.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/bc2*`
  - `kernel/src/fiber/testcmd.rs`
  - `test/szbc2-p1*.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/vm.rs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- `BR01-EX1` (scope exception for `kernel/src/fiber/vm.rs`):
  - Reason: `bc_lookup` (the candidate command lookup named in the task), `peel_wrappers`, and `PathSearch::{prepared, mode}` live in `kernel/src/fiber/vm.rs` (`#[cfg(feature = "bc2")] impl Fiber`) and are private to `fiber::vm`. Hooking inside `bc_lookup`'s `NLook::Missing` arm reuses the exact resolution and coverage order of shipped `vm.rs:2383` with ~12 lines and zero duplication.
  - Impact: Only inside `#[cfg(feature = "bc2")]` and `#[cfg(feature = "test-commands")]`; zero change to shipped core (`default = []`) or release core without `test-commands`.
  - Rollback: Revert the single commit adding the `#[cfg(feature = "test-commands")]` arm in `bc_lookup`.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree and branch `feat/szbc2-p1-testcmd`.
  - [x] Confirm scope boundaries.
- [ ] **Lot 1 — Wire test-commands hook in bc2**
  - [ ] Add `testcmd::is_test_cmd` helper in `kernel/src/fiber/testcmd.rs`.
  - [ ] Dispatch test commands in `bc2/dispatch.rs` (`poll_call` and `bc_handle_flow`) under `#[cfg(feature = "test-commands")]`.
  - [ ] Add `test/szbc2-p1.test.mjs` covering `l8a`/`l8b` parity, edge cases, and wrapper/shadowing order.
- [ ] **Lot 2 — Final validation**
  - [ ] `cargo test -p sentropic-bash-kernel --lib` (with and without `--features test-commands` and with `--features bc2,test-commands`).
  - [ ] Build, verify byte-identity for shipped core and release core without `test-commands`.
  - [ ] Verify `l8a` and `l8b` parity on `SZBC2_CORE` and switched build.
  - [ ] Verify `test/l1b-exec.test.mjs`, `test/l2.test.mjs`, `test/size-gate.test.mjs`, and `test/szbc2-p1.test.mjs`.
  - [ ] Remove `BRANCH.md` in the final commit.
