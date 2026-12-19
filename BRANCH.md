# SZ-BC2 S4a — Complete lexing and quoting

## Objective
Complete candidate engine lexing and quoting per SZ-BC2 §6.2 row S4a: single quotes, double quotes, ANSI-C `$'...'` quotes, locale `$"..."` quotes, backslash escaping, line continuations, NUL and surrogate handling, and late failures before writes, while keeping the lexer and word scanner resumable across polls with bounded work.

## Scope / Guardrails
- Branch `feat/szbc2-s4a` on `origin/feat/szbc2-s2b` in `tmp/szbc2-s4a`. Commit in `tmp/lane-clone` and deliver `tmp/lane.bundle`.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time.
- Use at most 900 changed lines in this slice and 150 per commit, merge commit excluded. Use only Rust, Node and shell.
- Bounded work per poll (16 × max(fuel, 16) ticks), no recursion on input-controlled depth, no panic paths, no `core::fmt`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `test/szbc2.test.mjs`
  - `test/szbc2-s4a.test.mjs`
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
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before extending scope.

## Feedback Loop
Slice S4a of SZ-BC2 §6.2. Every construct not modeled returns `sh2: unsupported` before effects; invalid scripts emit the shipped diagnostic.

## Plan / Todo (lot-based)
- [x] Add `bc2/quote.rs`, `Pool` in `bc2.rs`, and quoting/continuation support in `bc2/lex.rs`, `bc2/compile.rs`, and `bc2/dispatch.rs`.
- [x] Add Rust bounded-slice unit tests, `test/cases/szbc2/quoting.{case,snap}.json`, and `test/szbc2-s4a.test.mjs` differential + fuzz suite.
- [x] Merge `origin/feat/szbc2-s2b` (keeping the base work accounting, fuel-invariance and long-call parity tests) and resolve review-333-r1 (B1–B4).
- [x] Re-merge `origin/feat/szbc2-s2b` at its review-330-r3 tip (run-to-completion `s_last` accounting) and resolve review-333-r2 B1: no slice-owned accounting, long valid runs complete, no mid-run `sh2: unsupported`.
- [x] Rebuild, verify byte-identical release output and R4 delta, run parity and size tests.
