# SZ-BC2 S1b — Dispatch and suspend verified instructions

## Objective
Execute validated calls via the shared command services. Check work overflow, slicing, cancellation and cleanup across native and host suspension.

## Scope / Guardrails
- Stack `feat/szbc2-s1b` on `feat/szbc2-s1a` in `tmp/szbc2-s`. Commit in the local clone.
- Keep the default release byte-identical. Select the candidate only at compile time.
- Use at most 850 changed lines in this slice and 150 per commit. Use only Rust, Node and shell.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber.rs`
  - `kernel/src/cmd/mod.rs`
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/compile.rs`
  - `kernel/src/fiber/bc2/dispatch.rs`
  - `kernel/src/fiber/bc2/tests.rs`
  - `test/szbc2.test.mjs`
  - `test/cases/szbc2/**`
  - `test/parity/szbc2.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `docker-compose*.yml`
  - `Dockerfile*`
  - `size-budget.json`
  - `.track/**`
  - `bench/**`
  - `tools/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/**`
  - `test/**`
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before extending scope.

## Feedback Loop
S1b-EX1 adds the required black-box snapshot and replay for the two native commands. It affects tests only. Removing those two paths rolls it back. Stop at the preceding tested branch if a gate fails.

## Plan / Todo (lot-based)
- [ ] Verify the release baseline and the slice boundary in SZ-BC2 §6.2.
- [ ] Run both kernel test configurations and the cumulative candidate proofs.
- [ ] Rebuild, compare release hashes and named rules, run parity and size tests.
