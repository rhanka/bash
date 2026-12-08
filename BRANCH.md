# Perf: Snapshot measurement (SZ-A9)

## Objective
Measure the cold-start (M1) and first-family (M1c) cost of the Wasm-owned default snapshot vs. the plain kernel that initializes at instantiation, plus the raw/gzip size delta of `kernel.core.wasm` and the host JS delta.

## Scope / Guardrails
- Scope limited to the snapshot build variant, bench hook and size tests; no interpreter, `mem` or ABI changes.
- Make-only workflow; branch work in worktree `tmp/sz-a9`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Spec: `spec/lots/SZ.md` §5.3, §8.3 and OD12 (drop the snapshot whenever M1 stays under its cap without it).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `tools/build.mjs`
  - `bench/**`
  - `test/snapshot-less.test.mjs`
  - `tmp/REPORT.md`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `tools/build.mjs` (owner-protected path per SZ §8.1)
  - `bench/**` (owner-protected path per SZ §8.1)
- **Exception process**:
  - Declare exception ID `BR82-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- **BR82-EX1 — `tools/build.mjs`**: reason: provide the OD12 measurement variant (`SZ_NO_SNAPSHOT=1` / `tmp/` artefact) without touching the shipped build. Impact: ≤15 changed lines, default path unchanged when the flag is unset. Rollback: revert the flag and gating; `dist` build is byte-identical.
- **BR82-EX2 — `bench/**`**: reason: record M1/M1c for both variants against just-bash in CI so the keep/drop decision is measured, not guessed (SZ §5.3/§8.3). Impact: additive hook only — existing `M1`/`M2`/`M3a`/`M1c` judges and caps unchanged; snapshot rows are `info`-only and cannot fail the job. Rollback: revert the hook; baseline table is unchanged.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/sz-a9` and `harness check branch`.
  - [x] Confirm scope boundaries and declare `BR82-EXn` exceptions.
- [ ] **Lot 1 — No-snapshot variant and bench hook**
  - [ ] `tools/build.mjs`: `SZ_NO_SNAPSHOT=1` selects the plain kernel and writes under `tmp/` (host already handles the missing `__restore_default`).
  - [ ] `bench/`: CI hook measures M1/M1c for both variants against just-bash.
  - [ ] Lot gate: targeted `node --test` only (no full `make check`, no bench run).
- [ ] **Lot 2 — Tests, sizes and report**
  - [ ] `test/snapshot-less.test.mjs`: echo / function / pipeline identity + size measurement.
  - [ ] Measure raw and gzip-9 of `kernel.core.wasm` with/without the snapshot, plus host JS delta.
  - [ ] `tmp/REPORT.md` (≤12 lines) + `cargo clean` at the end.
