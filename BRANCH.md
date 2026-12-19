# SZ-BC2 S2c-1 — VFS redirections on the candidate engine

## Objective
Port literal VFS-only `>`, `>>` and `<` redirections (including numeric FD prefixes) on simple commands and pipeline stages to the candidate engine (`--features bc2`), with full FD cleanup on every unwind, pre-effect hard-limit checks and bounded per-poll work. Non-literal, host-mount, `/dev` and `noclobber` targets return `sh2: unsupported` at compile time before any effect; invalid redirection syntax emits the shipped diagnostic.

## Scope / Guardrails
- Stack `feat/szbc2-s2c1` on `origin/feat/szbc2-s2b` in `tmp/szbc2-s2c1`. Commit in the local clone.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time.
- Use at most 500 changed lines in this slice and 150 per commit, merge commit excluded. Use only Rust, Node and shell.
- Bounded work per poll, no recursion on input-controlled depth, no panic paths, no `core::fmt`, no `unsafe` outside `mem`/`glue`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `test/szbc2.test.mjs`
  - `test/cases/szbc2/**`
  - `test/parity/szbc2.test.mjs`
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
Slice S2c-1 of SZ-BC2 §6.2 (VFS redirections only; host-mount and `/dev` targets deferred to S2c-2).

## Plan / Todo (lot-based)
- [x] Declare S2c-1 scope and allowed paths in `BRANCH.md`.
- [x] Lex and compile literal VFS `>`, `>>`, `<` and FD prefixes on simple commands; reject non-literal, compound, function, host-mount, `/dev` and `noclobber` targets as unsupported before effects, and invalid syntax with the shipped diagnostic.
- [x] Dispatch VFS `REDIRECT` with pre-effect `maxArrayElements` admission, incremental input reading, incremental stdin staging, and FD restore on every unwind.
- [x] Add Rust kernel tests, differential Node tests (fuels 1, 7, 4096, max) including all review-331 B1/B2 rows, and `just-bash` oracle snapshots for VFS redirections.
- [x] Merge the S2b round-3 work accounting: no debt, no run-time unsupported; target resolution charges run through `bc_step` as one-shot crossing steps, and slices are checked against `16 × max(fuel, 16)` plus `s_last`.
- [x] Verify default byte-identity, R4 delta 0, cargo tests, parity and size-gate tests, and bundle `refs/heads/feat/szbc2-s2c1`.
