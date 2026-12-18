# SZ-BC2 S1a — Validate private shell chunks

## Objective
Encode checked instructions, patch branches and validate every chunk before use. Cover truncated operands, invalid joins, domains and return targets.

## Scope / Guardrails
- Stack `feat/szbc2-s1a` on `feat/szbc2-s0` in `tmp/szbc2-s`. Commit in the local clone.
- Keep the default release byte-identical. Select the candidate only at compile time.
- Use at most 850 changed lines in this slice and 150 per commit. Use only Rust, Node and shell.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/code.rs`
  - `kernel/src/fiber/bc2/code/tests.rs`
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
