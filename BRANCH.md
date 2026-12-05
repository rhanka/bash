# Fix: `test`/`[` file predicates and `[[ ]]` evaluation

## Objective
Fix `test -d DIR`, `[ -d DIR ]`, and all file predicates (`-e`, `-a`, `-f`, `-r`, `-w`, `-x`, `-s`, `-L`, `-h`) in `test`/`[`, and make `[[ ... ]]` evaluate its condition through the same zero-recursion, host-suspendable predicate logic.

## Scope / Guardrails
- Scope limited to the `test`/`[` builtin, the `[[ ]]` conditional command, shared file predicate evaluation, and their native/JS tests.
- Make-only workflow; branch work in worktree `tmp/ds-test-d`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English. No Docker, no network, no new crate, no `unsafe`, zero recursion.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/predicate.rs`
  - `kernel/src/fiber/test_builtin.rs`
  - `kernel/src/fiber/cond.rs`
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/testcmd.rs`
  - `kernel/src/fiber/tests.rs`
  - `test/**`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/mod.rs`
  - `kernel/src/fs.rs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
No exception needed: `Stat` from `VfsAccess::stat` already carries `mode`, `kind`, and `size` for both VFS and host mounts.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm worktree `tmp/ds-test-d` and branch `fix/test-d`.
  - [ ] Confirm scope boundaries; no `BRxx-EXn` exception required.
- [ ] **Lot 1 — Shared file predicates, `test`/`[`, and `[[ ]]`**
  - [ ] Implement iterative, host-suspendable file predicate evaluation shared by `test`, `[`, and `[[ ]]`.
  - [ ] Lot gate: `cargo test` for kernel + JS end-to-end test.
- [ ] **Lot 2 — Final validation**
  - [ ] `make check` green and `harness check scope` passing.
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
