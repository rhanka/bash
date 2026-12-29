# Release: Prepare `@sentropic/bash@0.1.0-rc.0` pre-release under `next`

## Objective

Prepare `@sentropic/bash@0.1.0-rc.0` (`publishConfig.tag: "next"`, `access: "public"`, Apache-2.0) per explicit owner order (`2026-12-28 20:45/20:49 EST`, relayed by `sentropic` and verified by `swarm`). No npm publish is executed by this PR.

## Scope / Guardrails

- Branch `chore/release-0.1.0-rc.0` in `tmp/release-rc0`, based on `bb9cd902ca`.
- Zero shipped JS/Wasm/Rust bytes changed; zero runtime dependencies added.
- Zero Python, zero AI attribution trailers; all text in English.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `README.md`
  - `CHANGELOG.md`
  - `package.json` (exception `BR451-EX1`)
  - `.github/workflows/publish-npm.yml` (exception `BR451-EX2`)
- **Forbidden Paths (must not change in this branch)**
  - `Makefile`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/**`
  - `host/**`
  - `tools/**`
- **Conditional Paths (allowed only with explicit exception)**
  - `package.json`
  - `.github/workflows/publish-npm.yml`
- **Exception process**
  - Record an approved exception ID `BRxx-EXn`, reason, impact and rollback in the Feedback Loop before editing a protected path.

## Feedback Loop

- **BR451-EX1** (`package.json`): Owner ordered pre-release publication of `@sentropic/bash` under `next` on `2026-12-28 20:49 EST` (verbatim: `"Faire publier putain"`, relayed by `sentropic` and verified by `swarm` at `2026-12-29T02:09:02Z`). Only changes `version` from `0.1.0` to `0.1.0-rc.0` (`publishConfig.tag` remains `"next"`, `access` remains `"public"`, `dependencies` remains `{}`). Rollback: revert the version line to `0.1.0`.
- **BR451-EX2** (`.github/workflows/publish-npm.yml`): Same owner pre-release preparation order. Adds `grep -qx 'package/NOTICE' tmp/release-pack/files.txt` alongside the existing `package/LICENSE` check so tarball hygiene verifies Apache-2.0 `NOTICE` presence; `workflow_dispatch` default remains `publish: false`. Rollback: revert the single added grep line.

## Plan / Todo (lot-based)

- [x] **Lot 0 — Baseline & exceptions**
  - [x] Confirm worktree `tmp/release-rc0` based on `bb9cd902ca`.
  - [x] Declare `BR451-EX1` and `BR451-EX2` in `BRANCH.md` (no changes to `tools/ci-scope.mjs`).
- [x] **Lot 1 — Release metadata & README warning**
  - [x] Bump `package.json` to `0.1.0-rc.0` (`next`), update `README.md` with explicit pre-release and unfinished-security-tests warning, update `CHANGELOG.md`, add `package/NOTICE` check to `publish-npm.yml`.
  - [x] Cross-family review: `muse-wonder-full-1.0` `max` `APPROVE`.
- [ ] **Lot 2 — Final validation**
  - [ ] CI green on PR `#451`.
  - [ ] Merge PR `#451` and dispatch `publish-npm.yml` (`publish=false`, `tag=next`).
