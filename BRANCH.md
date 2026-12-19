# SZ-BC2 S2a-3 — Isolated pipeline stages, error propagation and mounted I/O

## Objective
Add isolated pipeline stages, buffered pipes and their cleanup, negation, Stage A shell builtins and mounted I/O to the candidate engine. Require the full stage A hand, rejection and generated sets to admit B.

## Scope / Guardrails
- Stack `feat/szbc2-s2a3` on `origin/feat/szbc2-s2a2` merged with `origin/feat/szbc2-s2a1` in `tmp/szbc2-s2a3`. Commit in the local clone.
- Keep the default release byte-identical. Select the candidate only at compile time.
- Use at most 900 changed lines in this slice and 150 per commit. Use only Rust, Node and shell.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/code.rs`
  - `kernel/src/fiber/bc2/code/tests.rs`
  - `kernel/src/fiber/bc2/lex.rs`
  - `kernel/src/fiber/bc2/compile.rs`
  - `kernel/src/fiber/bc2/dispatch.rs`
  - `kernel/src/fiber/bc2/tests.rs`
  - `kernel/src/fiber/vm.rs`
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
Part 3 of the three-part S2a split (`S2a-split.md`). Stop at the preceding tested seam if a gate fails.

## Plan / Todo (lot-based)
- [ ] Verify the release baseline, R4 count and the S2a-3 boundary from `S2a-split.md`.
- [ ] Implement isolated stages, buffered pipes, negation, Stage A builtins and mounted I/O.
- [ ] Require full stage A hand, rejection and 2,000-script generated parity plus differential fuzz.
- [x] Merge S2a-2 and fix every review-329-r1 finding with differential tests across fuel 1, 4096 and max.
- [x] Merge S2a-2 round-3 fixes and resolve every review-329-r2 finding with differential tests across fuel 1, 4096 and max.
- [x] Rebuild, verify byte-identical release output and R4 delta = 0, run parity and size tests.
