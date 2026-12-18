# SZ-BC2 S0 — Select the fiber engine

## Objective
Isolate preparation and run/resume dispatch. Compare blank input, syntax errors and host epochs through the same fiber boundary.

## Scope / Guardrails
- Stack `feat/szbc2-s0` on `origin/main` in `tmp/szbc2-s`. Commit in the local clone.
- Keep the default release byte-identical. Select the candidate only at compile time.
- Use at most 600 changed lines in this slice and 150 per commit. Use only Rust, Node and shell.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/Cargo.toml`
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/bc2.rs`
  - `test/szbc2.test.mjs`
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
No exceptions. Stop at the preceding tested branch if a gate fails.

## Plan / Todo (lot-based)
- [ ] Verify the release baseline and the slice boundary in SZ-BC2 §6.2.
- [ ] Run both kernel test configurations and the cumulative candidate proofs.
- [ ] Rebuild, compare release hashes and named rules, run parity and size tests.
