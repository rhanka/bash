# feat: SZ-BC2 S6c traps, errexit, and scope restoration

## Objective
Implement slice S6c from `spec/lots/SZ-BC2.md` §6.2 in the feature-gated `bc2` candidate engine: `EXIT`/`ERR` traps, `trap` builtin support, `errexit` (`set -e`/`-o errexit`) semantics in all contexts (pipelines, `&&`/`||`, `if`/`while`/`until` conditions, subshells, functions, substitutions), and scope restoration on every unwind, preserving default shipped WASM identity.

## Scope / Guardrails
- Candidate engine only (`#[cfg(feature = "bc2")]`); zero behavioral change to the shipped default engine.
- Clean-room implementation; zero third-party deps; zero Python; zero `/tmp`; no AI attribution.
- Pre-effect rejection rule: `sh2: unsupported` may only be returned at compile/prepare time before any side effect, never mid-execution.
- Hard line-change cap: 900 lines (commits <= 150 lines each, atomic).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `test/szbc2-s6c.test.mjs`
  - `test/szbc2.test.mjs`
  - `test/cases/szbc2-s6c/**`
  - `test/parity/szbc2-s6c.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/trap*.rs`
  - `kernel/src/fiber/errexit.rs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- None currently open.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/szbc2-s6c`, lane clone, and shared cargo target symlinks.
  - [x] Declare scope boundaries in `BRANCH.md`.
- [ ] **Lot 1 — Bytecode markers and `bc2/traps.rs`**
  - [ ] Add `M_CHECK`, `M_C_PUSH`, `M_C_POP`, `M_SAFE` markers to `code.rs` and `b"trap"` to `builtins.rs`.
  - [ ] Add `kernel/src/fiber/bc2/traps.rs` for trap pre-validation, runtime execution, `errexit`, and fatal-error EXIT traps.
- [ ] **Lot 2 — Compile, dispatch, and function hooks**
  - [ ] Wire `set -e`/`errexit`, `trap` compile checks, and condition/check marks in `compile.rs`.
  - [ ] Wire `cond_depth`, `bc_check`, `EXIT`/`ERR` trap firing, and scope unwinds in `dispatch.rs` and `dispatch/func.rs`.
- [ ] **Lot 3 — Tests & oracle snapshots**
  - [ ] Update `set -e` expected-unsupported rows in `bc2/tests.rs` and `test/szbc2.test.mjs`.
  - [ ] Add `bc2/s6c_tests.rs`, `test/szbc2-s6c.test.mjs`, oracle cases/snapshots, and `test/parity/szbc2-s6c.test.mjs`.
- [ ] **Lot 4 — Final validation & bundle**
  - [ ] Run `cargo test`, `node tools/build.mjs`, parity/size-gate tests, report gzip delta and R4 delta.
  - [ ] Write `tmp/REPORT.md` and `tmp/lane.bundle`.
