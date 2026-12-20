# Fix: host-mounted fs cd, pushd, relative dot globbing, and mktemp check

## Objective
Fix P0 parity bugs where `new Bash({ fs: new InMemoryFs(...) })` (default separate isolation) and `new Bash({ fs: new OverlayFs(...) })` fail on `cd`, `pushd`, and relative `.`/`..` globbing (`./*`, `../*`, `src/../*`, `src/./*`), and verify `mktemp -d` and default layout expectations against the `just-bash` 3.6.0 oracle.

## Scope / Guardrails
- Scope limited to `kernel/src/fiber/**`, `host/core/facade.js` (only if required by oracle), and targeted tests / parity cases.
- Commits made in `tmp/lane-clone` on `fix/fs-option-cwd`, <= 150 changed lines each, no AI/agent attribution.
- Zero Python. All new text in English.
- Shared cargo target `/home/antoinefa/src/bash/tmp/cargo-target`, release only, `nice -n 19`, `CARGO_BUILD_JOBS=4`.
- No edits to `size-budget.json` or `.track`.
- No `unsafe` in kernel files outside `kernel/src/mem` and `kernel/src/glue`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/simple.rs`
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/dirstack.rs`
  - `kernel/src/fiber/fd_sched.rs`
  - `kernel/src/fiber/glob_walk.rs`
  - `host/core/facade.js`
  - `test/cases/fix-fs/**`
  - `test/parity/fix-fs.test.mjs`
  - `test/fs-option-cwd.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None expected.
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & reproduction**
  - [x] Confirm branch `fix/fs-option-cwd` in `tmp/lane-clone` with shared cargo target.
  - [x] Build baseline kernel (`dist/js/kernel/kernel.core.wasm`: 2200032 B raw, 894718 B gz, R4: 3593).
  - [x] Reproduce `cd`, `pushd`, `./*`, `../*`, and `mktemp -d` failures across `files`, `InMemoryFs`, and `OverlayFs`.
- [ ] **Lot 1 — Oracle verification & parity cases**
  - [ ] Add `test/cases/fix-fs/*.case.json` and record snapshots against `just-bash` 3.6.0.
- [ ] **Lot 2 — Kernel fix for host-mount `cd`/`pushd` and dot globbing**
  - [ ] Add shared host-suspendable directory check / realpath frame for `cd` and `pushd`.
  - [ ] Fix `glob_kind` for `.` and `..` segments on host mounts.
  - [ ] Adjust `defaultLayout` / `mktemp` only if required to match oracle.
- [ ] **Lot 3 — Tests & validation**
  - [ ] Add `test/parity/fix-fs.test.mjs` and `test/fs-option-cwd.test.mjs`.
  - [ ] Build, verify size/R4 delta, run targeted tests (`l1b-exec`, fs suites, new tests).
  - [ ] Remove `BRANCH.md` in final commit and create bundle.
