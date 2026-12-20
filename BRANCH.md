# Fix: Align bc2::sites cfg gate with fiber::sites and syntax::ANALYSIS_DEPTH

## Objective
Gate `kernel/src/fiber/bc2.rs`'s `pub(super) mod sites;` with `#[cfg(any(test, target_arch = "wasm32"))]` so native non-test builds and `cargo test` with `--features bc2` compile cleanly in both debug and release profiles while keeping the shipped core byte-identical.

## Scope / Guardrails
- Smallest possible change to align the cfg gate on `bc2::sites` with its caller (`fiber::sites`) and dependencies (`fiber::sites`, `syntax::ANALYSIS_DEPTH`).
- Branch work in `tmp/fix-bc2-cfg`, commits made in `tmp/lane-clone`.
- No AI/agent attribution (hook + CI). Zero Python. All new text in English.
- Do not edit `size-budget.json` or `.track/**`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/bc2.rs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/syntax.rs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- None.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm branch `fix/bc2-sites-cfg` from `origin/main` (`a53ab0088f1`).
  - [x] Reproduce `E0432` on native non-test `cargo check --lib --features bc2`.
  - [x] Record baseline shipped core size/hash (`2200032` B raw, `894718` B gz, sha256 `19570d23ff89e582e3e2366ca27adea73cf7bc8516704f4b541051f88cc677f5`).
- [ ] **Lot 1 — Align cfg gate**
  - [ ] Add `#[cfg(any(test, target_arch = "wasm32"))]` to `pub(super) mod sites;` in `kernel/src/fiber/bc2.rs`.
  - [ ] Verify native debug/release non-test checks, `--lib` tests (with and without `bc2` and `test-commands`), and `wasm32-wasip2` builds.
- [ ] **Lot 2 — Final validation**
  - [ ] Confirm shipped `kernel.core.wasm` byte identity vs `origin/main`.
  - [ ] Run `test/l1b-exec.test.mjs`, `test/l2.test.mjs`, and `test/size-gate.test.mjs`.
  - [ ] Bundle `refs/heads/fix/bc2-sites-cfg` and write `tmp/REPORT.md`.
