# SZ-BC2 S5a-2 — Array literal staging and review-334 fixes in the candidate engine

## Objective
Second half of slice S5a (PR #334 split at the SZ-BC2 §4 cap of 1,000 lines), stacked on `feat/szbc2-s5a1`. Record the
just-bash snapshot of the S5a oracle case, stage array literals (indexed) or build them in place with rollback (associative),
match shipped declare-family errors and statuses, and resolve review-334 r1/r2 with differential rows and a fuzz.
Part 1 (`feat/szbc2-s5a1`) holds array storage, literals, subscript assignment, declare and the oracle case.

## Scope / Guardrails
- Branch `feat/szbc2-s5a` (PR #334) merged with `feat/szbc2-s5a1`, resolved in favour of its later state; no history rewrite.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time (`--features bc2`).
- At most 1,000 changed lines vs `feat/szbc2-s5a1` and 150 per commit, merge commit excluded. Use only Rust, Node and shell.
- Bounded work per poll, no recursion on input-controlled depth, no panic paths, no `core::fmt`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `kernel/src/fiber/vm.rs` (only `#[cfg(feature = "bc2")]` items)
  - `test/szbc2-s5a.test.mjs`
  - `test/cases/szbc2-s5a/**`
  - `test/parity/szbc2-s5a.test.mjs`
  - `test/parity/exclusions.json` (drop the part-1 pending row of the S5a case)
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
Slice S5a of SZ-BC2 §6, part 2 of 2, stacked on `feat/szbc2-s5a1`.

## Plan / Todo (lot-based)
- [x] Oracle snapshot of `szbc2-s5a/arrays`; the part-1 exclusion row is removed.
- [x] Review-334 r1: element-0 append, readonly/export literals, subscript arithmetic errors, staged literals, keyed pairs.
- [x] Review-334 r2: a literal reading its own target, readonly violations ending only their stage, rows and fuzz. Review-338 r1: the part-1 gates are lifted (differential test per gate); `readonly -a`/`export -a` keep the scalar beside an empty indexed array, as shipped (F8).
- [x] Verify tests, build and shipped gzip delta 0.
