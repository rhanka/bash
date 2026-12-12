# Fix: relative timing gates for the L4 and L5 perf tests

## Objective
Replace the absolute millisecond ceilings of `test/l4-perf.test.mjs` and `test/l5-perf.test.mjs` with a
ratio against a calibration workload measured in the same run, so a loaded GitHub runner no longer fails
them without a code regression (owner decision 12/12, option "Mesure relative").

## Scope / Guardrails
- Scope limited to the two perf test files and one test-only helper; no kernel, host, WIT, tool or
  workflow change.
- Each gate keeps printing its measured median and its absolute ceiling for information.
- Make-only workflow; branch work in worktree `tmp/perf-relative`.
- Commits at most 150 changed lines each; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English. Not pushed by this lane; delivered as `tmp/lane.bundle`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `test/l4-perf.test.mjs`
  - `test/l5-perf.test.mjs`
  - `test/perf-relative.mjs` (new: calibration workload and the ratio gate)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/**`
  - `host/**`
  - `wit/**`
  - `tools/**`
  - `bench/**`
  - `size-budget.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `spec/lots/L4.md`, `spec/lots/L5.md` (one sentence each, recording the owner decision that moved the
    per-construct gate from an absolute ceiling to a calibration ratio)
- **Exception process**:
  - Declare exception ID `BR01-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- `BR01-EX1` (spec amendment, if used): reason — the spec is the accepted design record and still
  states an absolute ceiling; impact — documentation only, no code path; rollback — drop the sentence.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline, inventory and measurements**
  - [ ] Inventory every absolute millisecond assertion under `test/` and classify it (median gate, safety
        cap, single-shot latency).
  - [ ] Measure the quiet-machine medians of every L4/L5 benchmark and of the candidate calibration
        workloads; derive the ratios.
- [ ] **Lot 1 — Calibration protocol and the L4 gate**
  - [ ] `test/perf-relative.mjs`: one calibration workload, one measurement protocol, one ratio gate.
  - [ ] Convert the six `test/l4-perf.test.mjs` ceilings to ratios; keep the absolute numbers in the log.
  - [ ] Lot gate: run the file several times on a quiet machine.
- [ ] **Lot 2 — The L5 gate**
  - [ ] Convert the two `test/l5-perf.test.mjs` ceilings to ratios.
  - [ ] Lot gate: run the file several times on a quiet machine.
- [ ] **Lot 3 — Load and regression proofs**
  - [ ] Same files under a saturated CPU: absolute numbers above the old ceilings, ratios inside.
  - [ ] Temporary 2x slowdown of a measured path: the relative gate fails, then revert.
- [ ] **Lot N — Final validation**
  - [ ] `node tools/build.mjs`; gzip size and R4 panic-site delta reported.
  - [ ] PR body = this `BRANCH.md`; owner sign-off; remove `BRANCH.md` in the last commit before merge.
