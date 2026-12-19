# SZ-BC2 S5c — command substitutions, backquotes and substitution limits

## Objective
Slice S5c of `spec/lots/SZ-BC2.md` §6.2 for the private `bc2` candidate: command substitution `$(...)` and
backquotes in every word context the candidate compiles (arguments with field splitting and globbing, `for`
lists, assignments, conditions, here-strings, here-doc bodies, double quotes, nesting), trailing newline
stripping, exit status publication to `$?`, stage-local errors, `maxSubstitutionDepth`, and descriptor
cleanup on every unwind. Process substitution stays a compile-time rejection in this seam (split proposal in
the report).

## Scope / Guardrails
- Branch `feat/szbc2-s5c` in `tmp/szbc2-s5c`. Commit in `tmp/lane-clone` and deliver `tmp/lane.bundle`.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time.
- At most 900 changed lines in this slice and 150 per commit, merge commits and generated snapshots excluded.
- Bounded work per poll, no recursion on input-controlled depth, no panic paths, no `core::fmt`. `sh2: unsupported`
  only at compile time, before any effect.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `test/szbc2-s5c.test.mjs`
  - `test/szbc2.test.mjs` (rows that expected S5c constructs to be rejected)
  - `test/cases/szbc2-s5c/**`
  - `test/parity/szbc2-s5c.test.mjs`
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
Slice S5c of SZ-BC2 §6.2, first seam (S5c-1). Rejected before effects: process substitution `<(...)`/`>(...)`
and the `$(< file)` shorthand (proposed seams S5c-2 and S5c-3; any command of a substitution body that opens with a
redirect, such as `$(< f)`, `` `< f` ``, `$(0< f)` or `$(echo a; < f)`, is rejected at compile time), a computed redirect
target inside a body (`$(echo a > f$i)`), a substitution in command-name position or inside a braced expansion, a backslash inside a backquote of a here-doc body, a backslash-newline continuation inside backquotes, and
nesting deeper than three levels. Pre-existing and outside this slice: after a here-doc, shipped reports
`[[: command not found` for a following `[[ ]]` line while the candidate runs it (also on the PR base).

## Plan / Todo (lot-based)
- [x] Lexer: backquoted spans in words, double quotes and `$(...)` bodies.
- [x] Compiler: backquote bodies unescaped into the pool and compiled as children, unquoted substitutions in split
  words and `for` lists, a substitution body kept closed when its end is requeued after redirects.
- [x] Dispatch: `maxSubstitutionDepth` at substitution entry.
- [x] Rust tests, `test/szbc2-s5c.test.mjs` differential and fuzz, oracle case `test/cases/szbc2-s5c`.
