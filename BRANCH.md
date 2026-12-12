# Fix: relative timing gates for the L4 and L5 perf tests

## Objective
Replace the absolute millisecond ceilings of `test/l4-perf.test.mjs` and `test/l5-perf.test.mjs` with a
ratio against a calibration workload measured in the same run, so a loaded GitHub runner no longer fails
them without a code regression (owner decision 12/12, option "Mesure relative").

## Scope / Guardrails
- Scope limited to the two perf test files and one test-only helper; no kernel, host, WIT, tool or
  workflow change.
- Each gate keeps printing its measured median, its ratio and its former absolute ceiling.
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
  - `spec/lots/L4.md`, `spec/lots/L5.md` (the gate wording of both lots still states the absolute
    ceilings; not touched here, see `## Feedback Loop`)
- **Exception process**:
  - Declare exception ID `BR01-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception used.
- `attention` (owner): `spec/lots/L4.md` §5 and `spec/lots/L5.md` §7 still describe the gates as a
  median under an absolute ceiling (and L5 rejects a best-of-3 rule). Amending the lot specs is left to
  the owner; this branch records the decision in the two test files and in the commit message instead.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline, inventory and measurements**
  - [x] Inventoried every absolute millisecond assertion under `test/`: the eight perf medians of
        `test/l4-perf.test.mjs` and `test/l5-perf.test.mjs` (converted here), plus the abort bounds,
        anti-hang caps (750 ms to 60 000 ms) and single-shot latency bounds (10-250 ms) carried by 19
        other test files. None of those is a median gate; the tight ones (`l8b-limits` 10 ms,
        `l4-security` 50 ms, `size-gate` 50 ms, `l9a1-limits` 250 ms, `l4-caps` 10 s) still pass under
        a saturated CPU (110 tests, 0 failures), so this branch leaves them absolute.
  - [x] Measured the quiet and saturated medians of every L4/L5 benchmark and of five candidate
        calibration workloads; the dispatch-only `:` list is the only one that shares no mechanism with
        any subject and keeps its ratio under load.
- [x] **Lot 1 — Calibration protocol and the L4 gate**
  - [x] `test/perf-relative.mjs`: one calibration workload, one measurement protocol, one ratio gate.
  - [x] Converted the six `test/l4-perf.test.mjs` ceilings to ratios; absolute numbers stay in the log.
  - [x] Lot gate: the file passes in 20 consecutive runs, 10 of them under a saturated CPU.
- [x] **Lot 2 — The L5 gate**
  - [x] Converted the two `test/l5-perf.test.mjs` ceilings to ratios.
  - [x] Lot gate: the file passes in 20 consecutive runs, 10 of them under a saturated CPU.
- [x] **Lot 3 — Load and regression proofs**
  - [x] Under 28 CPU hogs the absolute medians reach 16-32 ms on four subjects (over the old 25/40 ms
        ceilings) while every ratio stays inside its ceiling.
  - [x] Four temporary 2x experiments (arithmetic, function calls twice, function calls doubled,
        eval) fail their gate at 11.6-20.1 ms, below the old absolute ceiling, then revert.
- [ ] **Lot N — Final validation**
  - [x] `node tools/build.mjs`; gzip size and R4 panic-site delta reported (both unchanged).
  - [ ] PR body = this `BRANCH.md`; owner sign-off; remove `BRANCH.md` in the last commit before merge.
