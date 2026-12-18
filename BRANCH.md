# SZ-BC2 S2a-1 — Incremental input cursor and pre-effect verification

## Objective
Preserve the candidate input cursor across polls and finish syntax verification before any effect, carrying literal and custom cases across long words, eight-token boundaries, late errors and exact work limits.

## Scope / Guardrails
- Stack `feat/szbc2-s2a1` on `origin/feat/szbc2-s1b` in `tmp/szbc2-s2a1`. Commit in the local clone.
- Keep the default release byte-identical. Select the candidate only at compile time.
- Use at most 600 changed lines in this slice and 150 per commit. Use only Rust, Node and shell.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/lex.rs`
  - `kernel/src/fiber/bc2/compile.rs`
  - `kernel/src/fiber/bc2/dispatch.rs`
  - `kernel/src/fiber/bc2/tests.rs`
  - `test/szbc2.test.mjs`
  - `test/cases/szbc2/**`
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
Part 1 of the three-part S2a split (`S2a-split.md`). Stop at the preceding tested seam if a gate fails.

## Plan / Todo (lot-based)
- [ ] Verify the release baseline and the S2a-1 boundary from `S2a-split.md`.
- [ ] Run both kernel test configurations and the S2a-1 cursor, late-error and work proofs.
- [ ] Rebuild, verify byte-identical release output and R4 delta = 0, run parity and size tests.
