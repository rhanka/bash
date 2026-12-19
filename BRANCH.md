# SZ-BC2 S4b-1 — Groups, subshells, here-docs and here-strings

## Objective
First seam of slice S4b (`spec/lots/SZ-BC2.md` §6.2): `{ }` groups, `( )` subshells, compounds after `&&`/`||`, here-docs (`<<`, `<<-`, quoted delimiters, expansion in bodies, several per line) and here-strings in the candidate engine, through the S4a Pool lexer. `case`, `select`, function definitions and the remaining loop forms are the proposed seam S4b-2.

## Scope / Guardrails
- Branch `feat/szbc2-s4b` in `tmp/szbc2-s4b`. Commit in `tmp/lane-clone` and deliver `tmp/lane.bundle`.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time.
- At most 900 changed lines in this slice and 150 per commit, merge commit and generated snapshots excluded. Rust, Node and shell only.
- Bounded work per poll, no recursion on input-controlled depth, no panic paths, no `core::fmt`. `sh2: unsupported` only at compile time, before any effect.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `kernel/src/fiber/vm.rs` (one wrapper inside an existing `#[cfg(feature = "bc2")]` block)
  - `test/szbc2-s4b.test.mjs`
  - `test/szbc2.test.mjs` (rows that expected S4b constructs to be rejected)
  - `test/cases/szbc2/s4b.*`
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
Slice S4b of SZ-BC2 §6.2, first seam. Unmodelled forms (`;` after a pending here-doc, unclosed bodies, redirects on compounds) return `sh2: unsupported` before effects.

## Plan / Todo (lot-based)
- [x] Groups and subshells: frames, isolated subshell stage, `&&`/`||` site kept across compounds.
- [x] Here-strings and here-docs: normalizer delimiter queue, lexer body look-ahead, body words, input redirects.
- [x] Rust tests, `test/szbc2-s4b.test.mjs` differential and fuzz, oracle case `test/cases/szbc2/s4b`.
