# feat: SZ-BC2 S7c completion and history builtins (integrated with main and S7b)

## Objective
Enable `complete`, `compgen`, `compopt` and `history` in the `bc2` candidate engine by reusing the native fiber services, matching shipped behaviour and coverage order across fuels 1/7/4096/max. Integrated with `origin/main` (PR #359) and `origin/feat/szbc2-s7b` (PR #354).

## Scope / Guardrails
- Scope limited to SZ-BC2 §6 row S7c (`complete`, `compgen`, `compopt`, `history`), merged with `origin/main` and `origin/feat/szbc2-s7b`.
- Default release build stays byte-identical to `origin/main` (all kernel additions behind `#[cfg(feature = "bc2")]`).
- `sh2: unsupported` only before any side effect (compile/prepare time).
- PR cap: <= 1,000 changed lines excluding `BRANCH.md` once PR #354 is on `main`.
- Commit cap: <= 150 changed lines per non-merge commit. Zero Python. English only. No AI attribution.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `kernel/src/fiber/compgen.rs` (only `#[cfg(feature = "bc2")]` items, zero default codegen change)
  - `kernel/src/fiber/unset.rs` (only `#[cfg(feature = "bc2")]` items, zero default codegen change)
  - `kernel/src/fiber/alias.rs` (visibility `pub(super)` for reuse only, zero default codegen change)
  - `kernel/src/fiber/vm.rs` (only `#[cfg(feature = "bc2")]` items)
  - `test/szbc2-s6b.test.mjs`
  - `test/szbc2-s7b.test.mjs`
  - `test/szbc2-s7c.test.mjs`
  - `test/parity/szbc2-s7b.test.mjs`
  - `test/parity/szbc2-s7c.test.mjs`
  - `test/cases/szbc2-s7b/**`
  - `test/cases/szbc2-s7c/**`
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
- **Conditional Paths**:
  - `DIVERGENCES.md`
- **Recorded exceptions**:
  - `BR-S7B-EX1`: update the two `unset`/`unset -f` function rows in `kernel/src/fiber/bc2/tests.rs` that S7b now supports instead of rejecting as `sh2: unsupported`.
