# Docs: Prepare npm pre-release metadata and documentation (PR #429)

## Objective
Prepare reversible npm pre-release metadata, root `README.md`, `CHANGELOG.md`, and `docs/FEATURE_MATRIX.md` while keeping both packages `"private": true` at `"0.0.0"`. No publish and no runtime code change.

## Scope / Guardrails
- Documentation, manifest metadata, and the matching `test/pack.test.mjs` file list only.
- Work in worktree `tmp/docs-npm-prep` on branch `docs/npm-release-prep`.
- Zero Python, zero new dependencies, zero `unsafe`, no AI/agent attribution trailers.
- Both `package.json` and `packages/bash-jco/package.json` remain `"private": true` at `"0.0.0"`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `README.md`
  - `CHANGELOG.md`
  - `docs/FEATURE_MATRIX.md`
  - `packages/bash-jco/README.md`
  - `test/pack.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/**`
  - `host/**`
  - `wit/**`
  - `size-budget.json`
  - `.track/**`
  - `Makefile`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception)**:
  - `package.json` (covered by `BR429-EX1`)
  - `packages/bash-jco/package.json` (covered by `BR429-EX1`)
- **Exception process**:
  - `BR429-EX1` declared below in `## Feedback Loop`.

## Feedback Loop
- **`BR429-EX1` (scope exception for `package.json` and `packages/bash-jco/package.json`)**:
  - **Reason:** Add reversible npm pre-release metadata (`publishConfig: { access: "public", tag: "next" }`, `repository`, `homepage`, `bugs`, `keywords`) and embed the three README-linked documents (`CHANGELOG.md`, `docs/FEATURE_MATRIX.md`, `docs/host-programs.md`) in the root tarball `"files"` list. Both manifests keep `"private": true` and `"version": "0.0.0"`, so npm still refuses to publish them.
  - **Impact:** Metadata and root tarball file list only; zero runtime, dependency, or WASM change. End-to-end verified by CI run `51847338003` (`test/pack.test.mjs`: `ok 682` for `@sentropic/bash` and `ok 688` for `@sentropic/bash-jco`).
  - **Rollback:** Revert commits `85b631c9fe` and the follow-up docs commit on `docs/npm-release-prep`.
- **Mistral `rev-429-r1` resolution**:
  - Blocking #1 (missing `BRANCH.md` / `BRxx-EXn`): resolved by this file and `BR429-EX1`.
  - Blocking #2 (`test/pack.test.mjs` not executed locally): already verified green in CI run `51847338003` (job `160291835257`: `ok 682` root tarball, `ok 688` `bash-jco` tarball).
  - Non-blocking #1 (`D3/D4/D5` ID collision with `SPEC_EVOL_BASH_SANDBOX.md`): defect IDs renamed to `DEF-D1`..`DEF-D5` across `docs/FEATURE_MATRIX.md`, `README.md`, and `CHANGELOG.md`.
  - Non-blocking #2 (`packages/bash-jco/README.md` pre-release note): added at the top of that file.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & scope boundaries**
  - [x] Worktree `tmp/docs-npm-prep` on `docs/npm-release-prep` from `47cc40d256`.
  - [x] Exception `BR429-EX1` recorded above.
- [x] **Lot 1 — Documentation & metadata (`85b631c9fe`)**
  - [x] Rewrite `README.md`, add `CHANGELOG.md` and `docs/FEATURE_MATRIX.md`.
  - [x] Update metadata and `"files"` in both manifests (`private: true` and `0.0.0` kept) and `EXPECTED_DEFAULT` in `test/pack.test.mjs`.
  - [x] CI run `51847338003`: `check` and `bench` `SUCCESS` (`test/pack.test.mjs` `ok 682` / `ok 688`).
- [x] **Lot 2 — Review remediation**
  - [x] Add `BRANCH.md` with `BR429-EX1`.
  - [x] Rename `D1`..`D5` defect IDs to `DEF-D1`..`DEF-D5`.
  - [x] Add pre-release note to `packages/bash-jco/README.md`.
- [ ] **Lot 3 — Final validation & owner sign-off**
  - [ ] Cross-family re-review (`rev-429-r2`) `APPROVE` and CI green.
  - [ ] Owner approval before merge; remove `BRANCH.md` before final merge if requested.
