# SZ-BC2 S3b — Parameters in the candidate engine

## Objective
Port parameter expansion to the bc2 candidate: every `${...}` form (default, assign, error, alternate,
length, substring, prefix/suffix removal, pattern substitution, case modification, indirection), the
special parameters (`$#`, `$@`, `$*`, `$?`, `$$`, `$!`, `$-`, `$0`, positional beyond 9), `set -u`
and the quoted versus unquoted `$@`/`$*` field rules. Every construct the candidate does not model
returns `sh2: unsupported` at compile time, before any effect.

## Scope / Guardrails
- Branch `feat/szbc2-s3b` from `origin/feat/szbc2-s2c1` (main + S2c-1). Commit in the local clone `tmp/lane-clone`.
- Keep the default release byte-identical (shipped core gzip delta 0). The candidate is `--features bc2` only.
- At most 900 changed lines in this slice and 150 per commit, merge commits and generated snapshots excluded.
- Bounded work per poll, no recursion on input-controlled depth, no panic paths, no `core::fmt`. Rust, Node and shell only.
- New engine code goes in `kernel/src/fiber/bc2/pexp.rs`; edits to shared bc2 files stay minimal.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `test/szbc2-s3b.test.mjs`
  - `test/cases/szbc2-s3b/**`
  - `test/parity/szbc2-s3b.test.mjs`
  - `test/szbc2.test.mjs` (only rows that expected `sh2: unsupported` for forms this slice admits)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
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
- Shared rows updated in `test/szbc2.test.mjs`: `echo $@`, top-level `set -u`, `${u:-x}`, `${u:=x}`, `${@:-x}`, `${#:-fallback}` and the hand case `a/unsupported-param-default` now run and match the shipped engine; replacement rows keep each rejection test.
Slice S3b of SZ-BC2 §6, row S3a / S3b. Stop at the last fully tested seam if the slice does not fit, with a measured split proposal.

## Plan / Todo (lot-based)
- [x] BRANCH.md with the slice's allowed paths (first commit).
- [x] Compile: braced and special expansions validated at compile time by the shared word parser (one scan step at most, no substitution).
- [x] Run: one shared word evaluation per expansion as the crossing step; split, quoted, pattern and scalar contexts.
- [x] `set -u`, `${x?}` and `${x=}`: rejected at compile time wherever the shipped error would be contained differently.
- [x] Differential tests and fuzz (`test/szbc2-s3b.test.mjs`), oracle snapshots (`test/cases/szbc2-s3b`).
