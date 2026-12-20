# feat: SZ-BC2 S7c completion and history builtins

## Objective
Enable `complete`, `compgen`, `compopt` and `history` in the `bc2` candidate engine by reusing the native fiber services, matching shipped behaviour and coverage order across fuels 1/7/4096/max.

## Scope / Guardrails
- Scope limited to SZ-BC2 §6 row S7c (`complete`, `compgen`, `compopt`, `history`).
- Default release build stays byte-identical to `origin/main` (all kernel additions behind `#[cfg(feature = "bc2")]`).
- `sh2: unsupported` only before any side effect (compile/prepare time).
- PR cap: <= 1,000 changed lines including snapshots/fixtures (slice target <= 900).
- Commit cap: <= 150 changed lines per commit. Zero Python. English only. No AI attribution.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/builtins.rs`
  - `kernel/src/fiber/bc2/comp.rs`
  - `kernel/src/fiber/bc2/compile.rs`
  - `kernel/src/fiber/bc2/dispatch.rs`
  - `kernel/src/fiber/bc2/dispatch/func.rs`
  - `kernel/src/fiber/bc2/s7c_tests.rs`
  - `kernel/src/fiber/bc2/tests.rs`
  - `kernel/src/fiber/bc2/traps.rs`
  - `kernel/src/fiber/compgen.rs`
  - `kernel/src/fiber/unset.rs`
  - `kernel/src/fiber/vm.rs`
  - `test/szbc2-s6b.test.mjs`
  - `test/szbc2-s7c.test.mjs`
  - `test/parity/szbc2-s7c.test.mjs`
  - `test/cases/szbc2-s7c/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths**: none.

## Plan / Todo
- [x] **Lot 0 — Baseline & constraints**: clone, link shared target, commit `BRANCH.md`.
- [x] **Lot 1 — Builtin admission & subshell isolation**: admit `history`, `complete`, `compopt`, `compgen`; isolate `comps`/`comp_default` in subshells.
- [x] **Lot 2 — `compgen` bc2 hooks**: `-A function`/`-A command` via `bc.fns`, `-F` via `bc2` call frames, `-C` via nested `bc2` chunk, and `-W` substitution support with compile-time guard.
- [x] **Lot 3 — Tests & verification**: Rust unit tests, `test/szbc2-s7c.test.mjs`, oracle snapshots under `test/cases/szbc2-s7c/`, `test/parity/szbc2-s7c.test.mjs`, build, size delta, bundle.
