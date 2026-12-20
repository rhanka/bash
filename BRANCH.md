# Fix: PR #368 round-1 review (R10 drop-glue, companion-pr1 wasm pin, divergences)

## Objective
Address PR #368 round-1 review (`CHANGES-REQUIRED`): keep `rules.r10` drop-glue count <= 266 without changing `size-budget.json`, replace the hard-coded wasm hash pin in `test/companion-pr1.test.mjs`, and document the confirmed pre-existing divergences in `DIVERGENCES.md` and `test/fs-option-cwd.test.mjs`.

## Scope / Guardrails
- Scope limited to `kernel/src/fiber/**`, `test/**`, and `DIVERGENCES.md`.
- Commits made in `tmp/lane-clone` on `fix/fs-option-cwd`, <= 150 changed lines each, no AI/agent attribution.
- Zero Python. All new text in English.
- Shared cargo target `/home/antoinefa/src/bash/tmp/cargo-target`, release only, `nice -n 19`, `CARGO_BUILD_JOBS=4`.
- No edits to `size-budget.json` or `.track`.
- No `unsafe` in kernel files outside `kernel/src/mem` and `kernel/src/glue`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/**`
  - `test/**`
  - `DIVERGENCES.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [ ] **Lot 1 — B1: R10 drop-glue fix**
  - [ ] Restructure `CdFrame` in `kernel/src/fiber/simple.rs` using `ManuallyDrop` (matching existing `CmdFrame` pattern) and eliminate `KVec<(KBytes, bool)>` drop glue.
  - [ ] Verify named core R10 <= 266 via `node tools/size-gate.mjs`.
- [ ] **Lot 2 — B2: `test/companion-pr1.test.mjs`**
  - [ ] Replace hard-coded length/sha256 pin with checks that `packages/bash-companion` does not depend on or import kernel artifacts and that the wasm loads and runs a trivial script.
- [ ] **Lot 3 — Note 1 divergences**
  - [ ] Document lexical `..` glob expansion and `CDPATH` empty-entry printing in `DIVERGENCES.md`, and flag known divergences (including V23 closed stdout) in `test/fs-option-cwd.test.mjs`.
- [ ] **Lot 4 — Verification & bundle**
  - [ ] Build, verify size gate, run `node --test 'test/*.test.mjs'` and compare failures against `origin/main`.
  - [ ] Remove `BRANCH.md` in final commit, write `tmp/lane.bundle` and `tmp/REPORT-fix.md`.
