# SZ-BC2 S2b — Stage B substitutions, redirections, defaults, arithmetic, equality and echo flags

## Objective
Port stage B control flow to the candidate engine: `$(...)` substitutions, `>`, `>>` and `<` redirections on simple commands, `${name:-word}` defaults, `$((a+b))` and `$((a-b))`, `[[ a == b ]]` and echo `-n`, `-e` and `-E`. Test pipeline errors, function redirections, nested substitution and branch exits, and carry the stage A suites forward. Every construct the candidate does not model returns `sh2: unsupported`; invalid scripts give the shipped diagnostic.

## Scope / Guardrails
- Stack `feat/szbc2-s2b` on `origin/feat/szbc2-s2a3` merged with `origin/feat/szbc2-s2a2` (round-1 fixes) in `tmp/szbc2-s2b`. Commit in the local clone.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time.
- Use at most 900 changed lines in this slice and 150 per commit, merge commit excluded. Use only Rust, Node and shell.
- Bounded work per poll, no recursion on input-controlled depth, no panic paths, no `core::fmt`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `kernel/src/fiber/vm.rs`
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
Slice S2b of SZ-BC2 §6.2. Stop at the last fully tested seam if the slice does not fit, with a measured split proposal.

## Plan / Todo (lot-based)
- [x] Merge the S2a-2 round-1 fixes and keep the S2a-3 pipeline proofs green under the unsupported contract.
- [ ] Lower and execute stage B constructs seam by seam, each with kernel tests and differential rows.
- [x] Record oracle snapshots for stage B cases and replay them on both cores.
- [x] Merge the S2a-3 round-2 fixes and resolve every review-330-r1 finding with differential tests across fuel 1, 4096 and max.
  - Aborts skip inline bodies; a capture status stays with its command; `[[ ! ...` and unary left operands are unsupported.
  - One-shot shared work past a slice end is carried as debt and paid one quantum per poll; the validator checks substitution targets.
- [x] Rebuild, verify byte-identical release output and R4 delta, run parity and size tests.
