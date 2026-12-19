# SZ-BC2 S2a-2 — Scalar words, lists, conditionals and loop bodies

## Objective
Add scalar and mixed words, variables, assignments, positional parameters, `$?`/`$#` splitting, short-circuit lists, conditionals and single-copy loop bodies to the candidate engine. Check failed conditions, zero iterations, counted loops, exits, names and empty fields.

## Scope / Guardrails
- Stack `feat/szbc2-s2a2` on `origin/feat/szbc2-s2a1` in `tmp/szbc2-s2a2`. Commit in the local clone.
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
Part 2 of the three-part S2a split (`S2a-split.md`). Stop at the preceding tested seam if a gate fails.

## Plan / Todo (lot-based)
- [ ] Verify the release baseline and the S2a-2 boundary from `S2a-split.md`.
- [ ] Run both kernel test configurations and the S2a-2 word, list, branch and loop proofs.
- [ ] Merge S2a-1 and return unsupported on every review-327-r1 row the candidate does not model.
- [ ] Fix review-327-r2: keep blanks after multiline quoted words; load IFS delimiters one chunk per tick.
- [ ] Rebuild, verify byte-identical release output and R4 delta = 0, run parity and size tests.
