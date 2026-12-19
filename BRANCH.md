# SZ-BC2 S4a — Complete lexing and quoting

## Objective
Complete candidate engine lexing and quoting per SZ-BC2 §6.2 row S4a: single quotes, double quotes, ANSI-C `$'...'` quotes, locale `$"..."` quotes, backslash escaping, line continuations, NUL and surrogate handling, and late failures before writes, while keeping the lexer and word scanner resumable across polls with bounded work.

## Scope / Guardrails
- Branch `feat/szbc2-s4a` on `origin/feat/szbc2-s2b` in `tmp/szbc2-s4a`. Commit in `tmp/lane-clone` and deliver `tmp/lane.bundle`.
- Keep the shipped default release byte-identical (shipped core gzip delta 0, R4 delta 0). All candidate code stays behind `#[cfg(feature = "bc2")]`.
- Hard cap 900 changed lines across the slice and 150 changed lines per commit (excluding merge commits).
- Bounded work per poll, no recursion on input-controlled depth (explicit stacks with caps), no panic paths, no `core::fmt`, no `unsafe`, zero Python, zero third-party dependencies.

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
- [x] **Lot 0 — Baseline & scope**
  - [x] Confirm worktree `tmp/szbc2-s4a`, baseline gzip and R4 count, and branch boundaries.
- [ ] **Lot 1 — Resumable pool, ANSI-C decoder and lexer quoting**
  - [ ] Add `bc2/quote.rs` (resumable ANSI-C `$'...'` decoder with streaming UTF-8/Latin-1 recovery and UTF-8 scalar length).
  - [ ] Add `Pool` in `bc2.rs` and update `bc2/lex.rs` for `$'...'`, `$"..."`, backslash escapes, bounded line-continuation stripping, comments in `$(...)`, NUL and UTF-16 columns.
- [ ] **Lot 2 — Compiler and dispatch integration**
  - [ ] Update `bc2/compile.rs` and `bc2/dispatch.rs` for `$'...'`, `$"..."`, trailing/multibyte backslash, literal `$`, static quoted command names, and pooled spans.
- [ ] **Lot 3 — Tests, oracle snapshots and verification**
  - [ ] Add Rust bounded-slice unit tests, `test/cases/szbc2/quoting.{case,snap}.json` oracle snapshots, and `test/szbc2-s4a.test.mjs` differential + random fuzz suite at fuels 1, 7, 4096, max.
  - [ ] Verify cargo test suites, default release build byte-identity, R4 delta 0, parity and size-gate tests, bundle and `tmp/REPORT.md`.
