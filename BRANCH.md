# SZ-BC2 S4c — Source spans, diagnostics, NUL/surrogate handling and compile-time late failures in the candidate engine

## Objective
Slice S4c of spec/lots/SZ-BC2.md §6 (row S4a/S4b/S4c, 900 lines): in the bc2 candidate compiler, reach byte
parity with the shipped engine on syntax error messages, line numbers and `$LINENO`, NUL and surrogate
handling, and detect late failures at compile time before any write. Differential tests vs shipped and the
oracle adapter at fuels 1/7/4096/max.

## Scope / Guardrails
- Branch `feat/szbc2-s4c` from `origin/main`; work in worktree `tmp/szbc2-s4c`, commits in `tmp/lane-clone`.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time (`--features bc2`).
- At most 900 changed lines vs `origin/main` and 150 per commit, merge commits and generated snapshots excluded.
- Bounded work per poll, no recursion on input-controlled depth, no panic paths, no `core::fmt`.
- `sh2: unsupported` only before any side effect (compile/prepare time). Never mid-execution.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**` (prefer new modules, e.g. `kernel/src/fiber/bc2/diag.rs`)
  - `kernel/src/fiber/vm.rs` (only `#[cfg(feature = "bc2")]` items)
  - `kernel/src/fiber.rs` (only `#[cfg(feature = "bc2")]` items)
  - `test/szbc2-s4c.test.mjs`
  - `test/cases/szbc2-s4c/**`
  - `test/parity/szbc2-s4c.test.mjs`
  - `test/parity/exclusions.json` (minimal, justified rows only)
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
  - `kernel/**` outside the allowed paths above
  - `test/**` outside the allowed paths above (shared `test/szbc2.test.mjs`, `kernel/src/fiber/bc2/tests.rs` stay append-only)
  - `DIVERGENCES.md`
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before extending scope.
- **Recorded exceptions**:
  - `BR-S4C-EX1` (review-349 round 1 B1 & note 8): update newly-admitted rows in `test/szbc2.test.mjs`, `test/szbc2-s4b.test.mjs`, `test/szbc2-s4b2.test.mjs`, and `kernel/src/fiber/bc2/tests.rs` where S4c now matches shipped/oracle output instead of returning `sh2: unsupported`. Impact: test assertions only (stale rejection assertions converted to differential checks at fuels 1/7/4096/max). Rollback: revert the test-row commits.

## Feedback Loop
Slice S4c of SZ-BC2 §6. Parallel slices S2c-2, S5b, S5c-1/2, S6a touch the same bc2 files; edits stay local
to this row, new modules preferred, shared files append-only.

## Plan / Todo (lot-based)
- [ ] Black-box probes of the shipped engine: syntax error text, line/column numbers, `$LINENO`, NUL bytes, lone surrogates, late failures.
- [ ] Diagnostics parity in the candidate compiler (new module `kernel/src/fiber/bc2/diag.rs` if needed).
- [ ] `$LINENO` support or conservative compile-time rejection matching shipped behaviour.
- [ ] NUL and surrogate handling parity.
- [ ] Late failures detected at compile time before any write.
- [ ] Rust bc2 tests + differential node tests `test/szbc2-s4c.test.mjs` (fuels 1/7/4096/max), oracle case `test/cases/szbc2-s4c/**` and parity test `test/parity/szbc2-s4c.test.mjs`.
- [ ] Final validation: cargo test (both feature configs), `node tools/build.mjs`, node --test of touched files, size gate, `rm -rf dist/js`.
