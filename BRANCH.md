# SZ-BC2 S5a — Arrays and attribute scopes in the candidate engine

## Objective
Complete arrays and attribute scopes in the bc2 candidate: indexed and associative arrays
(`a=(...)` literals, `a[i]=w` subscript assignment, `${a[i]}`, `${a[@]}`, `${a[*]}`,
`${#a}`, `${#a[i]}`, `${#a[@]}`), and the `declare`/`typeset`/`local`/`readonly`/`export`
attributes with their scoping through the existing stage save/restore. Check
`maxArrayElements` on every array build and expansion, keep empty fields distinct, and
restore scope on every unwind. Every construct the candidate does not model returns
`sh2: unsupported`; invalid scripts give the shipped diagnostic.

## Scope / Guardrails
- Stack `feat/szbc2-s5a` on `origin/feat/szbc2-s2b` (PR #330, stage B). Commit in the local clone `tmp/lane-clone`.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time (`--features bc2`).
- Use at most 900 changed lines in this slice and 150 per commit, merge commit excluded. Use only Rust, Node and shell.
- Bounded work per poll (16 × max(fuel, 16) ticks), no recursion on input-controlled depth, no panic paths, no `core::fmt`.
- New engine code goes in a new module `kernel/src/fiber/bc2/arrays.rs` where possible, so the parallel S2c-1 redirection lane merges cleanly.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `kernel/src/fiber/vm.rs` (only `#[cfg(feature = "bc2")]` items)
  - `test/szbc2-s5a.test.mjs`
  - `test/cases/szbc2-s5a/**`
  - `test/parity/szbc2-s5a.test.mjs`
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
  - `test/szbc2.test.mjs` (owned by the parallel S2c-1 lane)
  - `test/cases/szbc2/**` and `test/parity/szbc2.test.mjs` (owned by the parallel S2c-1 lane)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/**`
  - `test/**`
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before extending scope.

## Feedback Loop
Slice S5a of SZ-BC2 §6, row S5a. Stop at the last fully tested seam if the slice does not fit, with a measured split proposal.

## Plan / Todo (lot-based)
- [x] BRANCH.md with the slice's allowed paths (first commit).
- [x] Merge the `origin/feat/szbc2-s2b` base fixes; review-330-r2: a shared one-shot call (arithmetic, shell builtin, glob,
  subscript assignment, array element fetch) runs under a 255-tick cap from its own start via `bc_step`, no deferred debt;
  a call past the cap is unmodelled and returns `sh2: unsupported`. Property tests sweep work limits at fuel 1, 7, 4096 and max.
- [ ] Oracle probes: record just-bash snapshots for array literal, subscript assign, `@`/`*`/`#` expansions, empty fields, declare/local/readonly/export, stage/substitution scope isolation.
- [ ] Compiler: `name=(...)` literal lowering, `name[sub]=` assignment words, `${name[sub]}` / `${name[@]}` / `${name[*]}` / `${#...}` spans, declare-family command names.
- [ ] Dispatch: `ASET` op with `maxArrayElements` check, array `@`/`*` element expansion in `bc_piece`, `#` length spans, abort handling for subscript errors.
- [ ] Attribute builtins through the shared `exec_decl_cmd` / export-readonly path; readonly fatal, arith-subscript abort non-fatal.
- [ ] Rust unit tests (bc2 arrays suite) and differential node tests at fuels 1/7/4096/max plus a random fuzz over the slice's constructs.
- [ ] Parity cases + snapshots + parity test file; rebuild, verify shipped gzip delta 0 and R4 delta; REPORT.md and bundle.
