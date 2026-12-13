# Fix: judge the CI performance gates against just-bash

## Objective
Every CI performance gate compares `@sentropic/bash` with the pinned `just-bash` 3.6.0 on the same
runner, per workload (owner decision 12/12: "La vraie comparaison est avec just bash"). The check
job keeps the spec workloads as functional cases and no longer asserts a duration.

## Scope / Guardrails
- Scope limited to the perf-gate tests, the bench judges that replace them, and this declaration.
- Branch work in worktree `tmp/perf-relative`; commits in its temporary local clone, English only.
- Zero Python, no `/tmp`, shared Rust target, no benchmark series and no full `make check` here.
- No AI/agent attribution; release build only, one cargo compilation at a time.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `bench/workloads.mjs`
  - `bench/speed-gate.mjs`
  - `bench/run.mjs`
  - `test/l4-perf.test.mjs`
  - `test/l5-perf.test.mjs`
  - `test/perf-relative.mjs`
  - `test/perf-relative.test.mjs`
  - `test/bench-workload-gate.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/**`, `host/**`, `packages/**`, `tools/**`, `wit/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Declare exception ID `BR157-EXn` in `## Feedback Loop` before touching any conditional/forbidden
    path. Include reason, impact, and rollback strategy.

## Feedback Loop
- `bench.yml` needs no edit: the bench job already runs `bench/run.mjs` from the base commit, so the
  new judge reaches CI through the existing step and the SZ §8.1 judge separation is unchanged
  (a PR changing `bench/**` still triggers the PR-judge self-check).
- Behaviour guards keep their duration bounds: `test/l1b-exec.test.mjs`, `test/l1b-membrane.test.mjs`
  and `test/parity/harness.test.mjs` assert that an abort or a deadline returns promptly and that a
  virtual sleep does not sleep. Those are cancellation checks with no just-bash counterpart, not
  performance gates; `test/mem-allocator.test.mjs` and `kernel/tests/perf.rs` budget the native
  allocator, which just-bash does not have. Left untouched on purpose.
- The two L5 ceilings and the L4 linearity requirement are preserved: the linearity check now
  compares two medians of ours inside the bench (scale-invariant), not a ratio to a calibration.
- Native/JS divergence: none observed; the reference reproduces every workload oracle.
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Worktree `tmp/perf-relative` on `fix/perf-tests-relative`; `origin/main` already merged.
  - [x] Baseline: core gzip 517 039 B, R4 panic sites 3 474.
- [x] **Lot 1 — Workload table and the ratio judge**
  - [x] `bench/workloads.mjs`: the eight L4/L5 workloads plus the 10 KiB linearity pair, and the
        per-engine program that re-checks every oracle after the clock stops.
  - [x] `bench/speed-gate.mjs`: `decideWorkload`, `decideWorkloads`, `decideGrowth`, all fail closed.
  - [x] `bench/run.mjs`: interleaved rounds over ours and the pinned just-bash, pooled medians, the
        per-workload verdict folded into the job verdict, and the new summary table.
- [x] **Lot 2 — Check suite keeps the workloads only**
  - [x] `test/l4-perf.test.mjs` and `test/l5-perf.test.mjs` run the same table for its oracle output.
  - [x] `test/perf-relative.mjs` and `test/perf-relative.test.mjs` removed with the JavaScript loop.
  - [x] `test/bench-workload-gate.test.mjs` pins the gate's fail-closed and interleaving behaviour.
- [x] **Lot 3 — Ceilings from local measurements of main**
  - [x] Six campaigns of the shipped program, worst ratio x 1.7, rounded up to three decimals.
  - [x] A 3x slower engine fails all nine workloads; the unmodified build passes all nine.
- [x] **Lot 4 — Final validation**
  - [x] Release build in the clone; 94 node tests green over the seven touched/related files.
  - [x] Core gzip 517 039 B and R4 3 474 panic sites, both unchanged (JS and test code only).
  - [x] The real gate passes 9/9 on the packed build; a 3x slower engine fails 9/9.
  - [x] Bundle `tmp/lane.bundle` verified; details in `tmp/REPORT-fix-r3.md`.
