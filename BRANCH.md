# Build: pin Binaryen and run wasm-opt on the shipped kernel core

## Objective
Owner decision 05/12: pin Binaryen (native release binary, pinned version and sha256) and run `wasm-opt`
on the shipped kernel core WASM in the release build, to shrink the core and cut startup M1 before L5-3
(spec/lots/L5.md §8 and §9 Q-P1).

## Scope / Guardrails
- Tools lane only: no kernel, host, WIT or runtime change. `dependencies` stays empty; no new npm package.
- Binaryen comes from the official native release (no Docker, no Python), fetched and verified by
  `tools/fetch-tools.mjs` like wasm-tools.
- Flags chosen by measurement (-Oz, -Os, -O2, with and without `--converge`), with the kernel's feature
  set enabled explicitly. The test kernel and the probe stay unoptimized.
- Correctness first: `make check` fully green on the optimized build (ABI check, component wrapping, G3).
- Gate L2 budgets are unchanged. Measured with the gate 10 protocol (at least 3 back-to-back pairs).
- Branch work in worktree `tmp/wasm-opt`. No AI/agent attribution (hook + CI). Zero Python. English only.
- Each commit changes 150 lines or fewer (this file excepted).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `tools/**`
  - `plan/reports/GATE_L2.md`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `package.json`, `packages/bash-jco/package.json`
  - `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `kernel/**`, `host/**`, `wit/**`, `types/**`, `Cargo.toml`, `Cargo.lock`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `Makefile`
  - `test/measure-l2.test.mjs`, `test/gates.test.mjs`, `test/fetch-tools.test.mjs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- BR53-EX1. Paths: `test/fetch-tools.test.mjs`, `test/measure-l2.test.mjs`. Reason: the new pin field
  `extract` in `tools/fetch-tools.mjs` needs its own tests (kept members only, option-like or parent
  members refused), and the `--variant wasm-opt` result of `tools/measure-l2.mjs` stops saying that
  Binaryen is not pinned. Impact: tests only, no runtime or budget change. Rollback: revert these commits.
- agent: `attention` — plain `-Oz`/`-Os`/`-O2` slow M1 by about 3.3 ms (Binaryen inlining undoes the
  `#[inline(never)]` cold-arm outlining, so V8 compiles more on the first exec). The build uses
  `--no-inline=* -Oz`: loader core 891,316 -> 768,596 B raw, 312,834 -> 299,426 B gzip; M1 median of 3
  pairs 24.039 -> 23.555 ms (small, within the per-pair spread). Details in `plan/reports/GATE_L2.md`.
- agent: `attention` — a tools dir without `binaryen-132` fails the offline build until
  `node tools/fetch-tools.mjs` runs once online (CI already does, its cache key hashes `tools/pins.json`).

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Worktree `tmp/wasm-opt` from main 06489b5; hooks installed.
  - [x] Baseline build and gate 10 numbers on the unoptimized core.
- [x] **Lot 1 — Pin Binaryen**
  - [x] `tools/pins.json`: Binaryen 132 (`version_132`) x86_64-linux release, sha256; extract only `wasm-opt`.
- [x] **Lot 2 — wasm-opt in the release build**
  - [x] `tools/build.mjs` + `tools/components.json`: optimize the kernel core before the snapshot.
  - [x] Flag selection by measurement; feature flags explicit.
- [x] **Lot 3 — Measurement and report**
  - [x] 3 back-to-back pairs of `node tools/measure-l2.mjs`; update `plan/reports/GATE_L2.md`.
  - [x] Reproducibility: two builds, same bytes (G3 and a manual double build).
- [ ] **Lot N — Final validation**
  - [x] `make check`
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
