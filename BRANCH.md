# SZ-BC2 S4b-2 — case, remaining loop forms, select and compound keyword forms

## Objective
Second seam of slice S4b (`spec/lots/SZ-BC2.md` §6.2), stacked on S4b-1 (`feat/szbc2-s4b`): `case` with `;;`, `;&`,
`;;&`, `(pat|pat)` and the shipped status rules (a non-popping case TEST, an explicit subject drop and their
validator rules), `for x; do`, `for x do`, `for x` + newline + `in`, `for ((init; cond; step))`, `select` as the plain
command name shipped runs, empty `if`/`while`/`until` conditions, and closing keywords right after a compound
(`if (false) then`, `{ (a) }`). Function definitions and redirects on compounds stay in the proposed seam S4b-3.

## Scope / Guardrails
- Branch `feat/szbc2-s4b2` in `tmp/szbc2-s4b2`. Commit in `tmp/lane-clone` and deliver `tmp/lane.bundle`.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time.
- At most 900 changed lines in this slice and 150 per commit, merge commits and generated snapshots excluded.
- Bounded work per poll, no recursion on input-controlled depth, no panic paths, no `core::fmt`. `sh2: unsupported`
  only at compile time, before any effect.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `kernel/src/fiber/vm.rs` (one wrapper inside an existing `#[cfg(feature = "bc2")]` block)
  - `test/szbc2-s4b2.test.mjs`
  - `test/szbc2.test.mjs` (rows that expected S4b-2 constructs to be rejected)
  - `test/cases/szbc2/s4b2.*`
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
Slice S4b of SZ-BC2 §6.2, second seam. Unmodelled forms (case inside `$(…)`, extglob groups in patterns, C-style
headers without exactly two `;`, `break`/`continue`) return `sh2: unsupported` before effects. Also rejected
before effects: `;;` outside a `case` arm list (`case … ;;; esac`, `esac;;`), and a loop over the parameters in a script
that may turn `set -u` on. The implicit list matches shipped; shipped differs from just-bash 3.6.0 on a non-default
`IFS` and on a tab-only parameter (pre-existing, outside this slice).

## Plan / Todo (lot-based)
- [ ] `case`: lexer terminators, compile states, case TEST and subject drop, status rules.
- [ ] Loop forms: implicit lists (each parameter split alone, empty ones dropped, no glob: the shipped rule), C-style `for`, empty conditions, closing keywords after compounds, `select`.
- [ ] Rust tests, `test/szbc2-s4b2.test.mjs` differential and fuzz, oracle case `test/cases/szbc2/s4b2`.
