# SZ-BC2 S5b — IFS field splitting, brace expansion and pathname globbing

## Objective
Slice S5b (`spec/lots/SZ-BC2.md` §6, row S5a / S5b / S5c): in the candidate engine, IFS field splitting (default and custom IFS, whitespace and non-whitespace delimiters, empty fields), brace expansion (lists, ranges, steps, nesting, prefixes and suffixes, limits) and pathname globbing over the VFS and host mounts (`*`, `?`, `[...]`, classes, dotfiles, no-match, glob limits), byte-identical to the shipped engine.

## Scope / Guardrails
- Branch `feat/szbc2-s5b` in `tmp/szbc2-s5b`. Commit in `tmp/lane-clone` and deliver `tmp/lane.bundle`.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time.
- At most 900 changed lines in this slice and 150 per commit, merge commit and generated snapshots excluded. Rust, Node and shell only.
- Bounded work per poll, no recursion on input-controlled depth, no panic paths, no `core::fmt`. `sh2: unsupported` only at compile time, before any effect.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `kernel/src/fiber/syntax.rs`, `kernel/src/fiber/syntax/parser.rs` (one argument-word parser entry under `#[cfg(feature = "bc2")]`)
  - `test/szbc2-s5b.test.mjs`
  - `test/szbc2.test.mjs` (rows that expected an unquoted `*` to be rejected)
  - `test/cases/szbc2-s5b/**`
  - `test/parity/szbc2-s5b.test.mjs`
  - `test/parity/exclusions.json` (one row for the shipped-core divergence case)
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
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before extending scope.

## Feedback Loop
Slice S5b of SZ-BC2 §6. Brace words with substitutions, arithmetic, tilde or non-plain parameters, brace words longer than one scan step, mixed-case letter ranges in a `for` list, glob options (`shopt`, `set -f`) and tilde stay rejected with `sh2: unsupported` before effects.

## Integration with S5a (PR #334) and S2c-2 (PR #344)
`feat/szbc2-s2c2` (which already merges `feat/szbc2-s5a`) is merged into this branch (merge commit only, both sides kept). Their scope joins the allowed paths: `kernel/src/fiber/vm.rs` (one `#[cfg(feature = "bc2")]` module declaration), `test/szbc2-s2c2.test.mjs`, `test/szbc2-s5a.test.mjs`, `test/cases/szbc2-s2c2/**`, `test/cases/szbc2-s5a/**`, `test/parity/szbc2-s2c2.test.mjs`, `test/parity/szbc2-s5a.test.mjs`.
Mark values: `M_DECL` (S5a) keeps 27, `M_GLOB`/`M_BRACE` move to 28/29; the code check still rejects a bare `M_DECL`. Array literal elements keep glob and brace bytes rejected at compile time.

## Plan / Todo (lot-based)
- [ ] Lexer glob and brace flags, `M_GLOB` and `M_BRACE` marks, brace words through the shared parser and brace expansion.
- [ ] Rust tests, `test/szbc2-s5b.test.mjs` differential, limits, work-limit fuel invariance and fuzz.
- [ ] Oracle cases `test/cases/szbc2-s5b` and parity test.
