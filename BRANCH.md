# SZ-BC2 S7b — Alias and function lifetime in the candidate engine

## Objective
Slice S7b of spec/lots/SZ-BC2.md §6 (row S7a/S7b/S7c, 900 lines): alias and function lifetime in the
`bc2` candidate engine (definition, redefinition, `unset`/`unset -f`, recursion limits, alias
expansion order and coverage order, functions defined inside functions and subshells, declaration
output), reusing native services. Differential tests vs shipped and the oracle adapter at fuels
1/7/4096/max.

## Scope / Guardrails
- Branch `feat/szbc2-s7b` from `origin/feat/szbc2-s4c`; work in worktree `tmp/szbc2-s7b`, commits in `tmp/lane-clone`.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time (`--features bc2`).
- At most 900 changed lines vs PR base and 150 per commit, merge commits and generated snapshots excluded.
- Bounded work per poll, no recursion on input-controlled depth, no panic paths, no `core::fmt`.
- `sh2: unsupported` only before any side effect (compile/prepare time). Never mid-execution.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**` (prefer new module `kernel/src/fiber/bc2/alias.rs`)
  - `kernel/src/fiber/vm.rs` (only `#[cfg(feature = "bc2")]` items)
  - `kernel/src/fiber/unset.rs` (only `#[cfg(feature = "bc2")]` items)
  - `kernel/src/fiber/alias.rs` (visibility `pub(super)` for reuse only, zero default codegen change)
  - `test/szbc2-s7b.test.mjs`
  - `test/cases/szbc2-s7b/**`
  - `test/parity/szbc2-s7b.test.mjs`
  - `test/parity/exclusions.json` (minimal, justified rows only)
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
  - `kernel/**` outside the allowed paths above
  - `test/**` outside the allowed paths above (shared `test/szbc2.test.mjs`, `kernel/src/fiber/bc2/tests.rs` stay minimal/append-only)
  - `DIVERGENCES.md`
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before extending scope.
- **Recorded exceptions**:
  - `BR-S7B-EX1`: update the two `unset`/`unset -f` function rows in `kernel/src/fiber/bc2/tests.rs` that S7b now supports instead of rejecting as `sh2: unsupported`. Impact: test assertions only. Rollback: revert the test-row edit.
- **Explicit design decision (B2/B3)**:
  - When `expand_aliases` is active (in script or inherited env), `bc2` rejects at compile time (before any side effect) any non-literal alias definition (e.g. `alias bad="$v"`), any `BASH_ALIAS_*` assignment or unsupported env entry, any dynamic command word (`$c`), and any literal alias value rejected by `bc2`'s own `Front` (including `eval`, `source`, `$LINENO`, `$PIPESTATUS`, here-docs). Literal alias values with syntax/lexer errors stay admitted and are handled at exec time by `bc_alias_compile_err` in parity with shipped.

## Feedback Loop
Slice S7b of SZ-BC2 §6. Built on `origin/feat/szbc2-s4c` (`b21478e7105`). Keeps edits local, prefers
new module `kernel/src/fiber/bc2/alias.rs`, and uses the shared cargo target.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**: `BRANCH.md`, shared target links, baseline build size & R4 count.
- [ ] **Lot 1 — Function lifetime**: `unset`/`unset -f` wired to `bc2`, remove `unset`/def mutual exclusion and 64-site cap, verify redefinition, nesting, subshells, `maxCallDepth`, and `type`/`command -v` output.
- [ ] **Lot 2 — Alias lifetime & expansion**: admit `alias`/`unalias`, add `bc2/alias.rs` reusing `fiber/alias.rs` services for exec-time expansion, trailing-space chaining, active-set cycle guard, syntax containment, limits, and coverage order.
- [ ] **Lot 3 — Verification**: Rust `bc2` tests (with and without `test-commands`), Node differential tests (`test/szbc2-s7b.test.mjs`) across fuels 1/7/4096/max, oracle snapshot (`test/cases/szbc2-s7b/**`), parity test (`test/parity/szbc2-s7b.test.mjs`), size delta, and `lane.bundle`.
