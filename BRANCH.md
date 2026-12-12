# Fix: relative timing gates for the L4 and L5 perf tests

## Objective
Replace the absolute millisecond ceilings of `test/l4-perf.test.mjs` and `test/l5-perf.test.mjs` with a
ratio against a calibration workload measured in the same run, so a loaded GitHub runner no longer fails
them without a code regression (owner decision 12/12, option "Mesure relative"), while a real 2x
regression of a measured path still fails the gate (owner decision of the first review round).

## Scope / Guardrails
- Scope limited to the two perf test files and one test-only helper; no kernel, host, WIT, tool or
  workflow change.
- Each gate keeps printing its measured median, its ratio and its former absolute ceiling.
- Test-only: `dist/js/kernel/kernel.core.wasm` (1 287 846 B raw, 515 631 B gzip -9) and the `rules.r4`
  panic-site count (3 474 of 3 599) are unchanged.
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
  the owner; this branch records the decision in the two test files and in the commit messages instead.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline, inventory and measurements**
  - [x] Inventoried every absolute millisecond assertion under `test/`: the eight perf medians of
        `test/l4-perf.test.mjs` and `test/l5-perf.test.mjs` (converted here), plus the abort bounds,
        anti-hang caps (750 ms to 60 000 ms) and single-shot latency bounds (10-250 ms) carried by 19
        other test files. None of those is a median gate; the tight ones (`l8b-limits` 10 ms,
        `l4-security` 50 ms, `size-gate` 50 ms, `l9a1-limits` 250 ms, `l4-caps` 10 s) still pass under
        a saturated CPU (110 tests, 0 failures), so this branch leaves them absolute.
- [x] **Lot 1 — Calibration workload**
  - [x] `test/perf-relative.mjs`: the calibration workload is 4 000 `:` commands separated by `;`, so the
        shell dispatches 4 000 commands. The first round shipped `": ".repeat(4000)`, a single command
        with 3 999 arguments that timed argument handling instead of dispatch (review B1).
  - [x] Every block asserts exit status 0, empty stderr and the expected stdout, and a test asserts the
        workload shape and a clean run, so a refused, truncated or limit-exhausted run cannot pass as a
        measurement (review B3).
- [x] **Lot 2 — Measurement protocol and estimator**
  - [x] Pairs of eight blocks, the two ABBA layouts back to back, so each side is timed four times, twice
        inner and twice outer, and both sides are centred on the same interval. A single ABBA layout
        read one side ~6 % slower than the other on a busy machine, which made the median jump between
        two clusters (found while validating the review's interference scenario).
  - [x] Gate on the median of the clean pair ratios, never a minimum, and discard a pair only when one
        side's samples span more than 2.5x, a criterion that never looks at the ratio. No best-of-N
        retry: a run that cannot collect 13 clean pairs fails instead of passing (review B2).
  - [x] Unbiasedness measured, not assumed: calibration against itself reads 1.003, half the dispatches
        0.512, a quarter 0.250, so the estimator is proportional and the calibration workload is a
        linear reference.
- [x] **Lot 3 — The eight ceilings and their sensitivity**
  - [x] Recalibrated all eight ceilings from 18 runs at OS load 33-60 on 32 cores (6 busy, 6 with 16 CPU
        hogs, 6 with 8 bursty hogs): ceiling = 1.35 x the median ratio, at least 24 % headroom over the
        worst ratio measured and 32 % of deflation tolerated before a 2x regression could pass.
  - [x] Regression sensitivity measured on all eight workloads, under both loaded conditions: doubling
        the measured work raises the ratio 1.71-2.01x and fails the gate in all 8 cases, by 25-49 %.
  - [x] The linearity check compares 50 KiB against 10 KiB as a ratio of two ratios measured in the same
        run, so it no longer discards the calibration measurements (review note).
  - [x] Lot gate: `test/l4-perf.test.mjs` and `test/l5-perf.test.mjs` pass in 22 consecutive runs at OS
        load 36-50 (10 busy, 6 with 16 CPU hogs, 6 with 8 bursty hogs), 10 tests each.
- [ ] **Lot N — Final validation**
  - [x] `node tools/build.mjs`; gzip size and R4 panic-site delta reported (both unchanged).
  - [ ] PR body = this `BRANCH.md`; owner sign-off; remove `BRANCH.md` in the last commit before merge.
