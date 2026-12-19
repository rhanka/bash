# SZ-BC2 S4b-3 — functions, return, break and continue, redirects on compounds

## Objective
Third seam of slice S4b (`spec/lots/SZ-BC2.md` §6.2), stacked on S4b-2 (`feat/szbc2-s4b2`): function definitions in
both syntaxes (`name() { …; }` and `function name { …; }`), calls through call frames that swap positionals, `return`
with the shipped status rules, recursion bounded by `maxCallDepth`, redirections on compound commands, and
`break`/`continue` with levels. `local` waits for the S5a scope rules (not on main yet) and stays rejected.

## Scope / Guardrails
- Branch `feat/szbc2-s4b3` in `tmp/szbc2-s4b3`. Commit in `tmp/lane-clone` and deliver `tmp/lane.bundle`.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time.
- At most 900 changed lines in this slice and 150 per commit, merge commits and generated snapshots excluded.
- Bounded work per poll, no recursion on input-controlled depth, no panic paths, no `core::fmt`. `sh2: unsupported`
  only at compile time, before any effect.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `kernel/src/fiber/vm.rs` (inside an existing `#[cfg(feature = "bc2")]` block only)
  - `test/szbc2-s4b3.test.mjs`
  - `test/szbc2.test.mjs`, `test/szbc2-s4*.test.mjs` (rows that expected S4b-3 constructs to be rejected)
  - `test/cases/szbc2/s4b3.*`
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
Slice S4b of SZ-BC2 §6.2, third seam. Unmodelled forms (`local`, `exit` or `return` crossing a stage, a subshell or
a substitution inside a function, non-literal loop counts) return `sh2: unsupported` before effects.

## Plan / Todo (lot-based)
- [ ] Function definitions, call frames, `return`, recursion limit.
- [ ] `break` and `continue` with levels.
- [ ] Redirections on compound commands.
- [ ] Rust tests, `test/szbc2-s4b3.test.mjs` differential and fuzz, oracle case `test/cases/szbc2/s4b3`.
