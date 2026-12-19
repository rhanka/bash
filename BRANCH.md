# SZ-BC2 S5a-1 — Core arrays and declare attributes in the candidate engine

## Objective
First half of slice S5a (PR #334 split at the SZ-BC2 §4 cap of 1,000 lines). Add the core of arrays and attribute
scopes to the bc2 candidate: array storage, `a=(...)` literals, `a[i]=w` subscript assignment, `${a[@]}`/`${a[*]}`/`${#a[@]}`
expansions and `declare`/`typeset`/`local`/`readonly`/`export` operands, with the differential tests and the oracle case.
Part 2 (`feat/szbc2-s5a`, stacked on this branch) brings the oracle snapshot, literal staging, the review-334 fixes and rows.

## Scope / Guardrails
- Branch `feat/szbc2-s5a1` at `3ebdf6e2677` (first-parent ancestor of `feat/szbc2-s5a`), merged with `origin/main`; no history rewrite.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time (`--features bc2`).
- At most 1,000 changed lines vs `origin/main` and 150 per commit, merge commit excluded. Use only Rust, Node and shell.
- Bounded work per poll, no recursion on input-controlled depth, no panic paths, no `core::fmt`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `kernel/src/fiber/vm.rs` (only `#[cfg(feature = "bc2")]` items)
  - `test/szbc2-s5a.test.mjs`
  - `test/szbc2.test.mjs` (drop the `foo=(a b)` unsupported row, as in `feat/szbc2-s5a`)
  - `test/cases/szbc2-s5a/**`
  - `test/parity/szbc2-s5a.test.mjs`
  - `test/parity/exclusions.json` (one pending row for the S5a case until part 2 records its snapshot)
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
  - `DIVERGENCES.md`
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before extending scope.

## Feedback Loop
Slice S5a of SZ-BC2 §6, part 1 of 2. Part 2 is `feat/szbc2-s5a` merged with this branch.

## Plan / Todo (lot-based)
- [x] Arrays, subscript assignment, `@`/`*`/`#` expansions and declare-family operands in bc2 (`arrays.rs`).
- [x] Rust bc2 tests and differential node tests (fuels 1/7/4096/max), oracle case and parity test.
- [x] Merge `origin/main` (base accounting wins, Pool lexer API from S4a) as resolved later in `feat/szbc2-s5a`.
- [x] Review-338 r1: part-1 gates reject at compile time what part 2 models (append, readonly/export and `-i`/`-l`/`-u` literals, non-digit keys, literal words with unquoted, list or target-reading expansions, mixed keyed/auto or associative pairs, readonly with a pipe or substitution, typed re-declarations, subscript and `-a`/`-A` readonly/export operands, repeated readonly/export operands or beside an array); element-0 append, in-place `export`, list caching and assignment arithmetic errors match shipped.
- [x] Verify tests, build and shipped gzip delta 0.
