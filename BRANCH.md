# Fix: restore the M2/M3a/M1c bench timing methods that RECORDED was calibrated on

## Objective
Every bench run is void since PR #89: the validity band (§8.3) needs the reference on the runner within
0.6x-1.25x of `RECORDED`, and #89 changed the measurement methods `RECORDED` was recorded with (M2 ref
0.672 vs 0.36, M3a 0.831 vs 0.44, M1c 30.5 vs 0.68). Restore the 038a6ab timing semantics while keeping
every other #89 improvement, and remove a test assertion that breaks any branch whose `BRANCH.md` template
mentions the word "agent".

## Scope / Guardrails
- Scope limited to `bench/workloads.mjs`, `bench/run.mjs` and `test/sz-0b-bench.test.mjs`.
- Make-only workflow; branch work in worktree `tmp/sz-0b-r`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- No new dependency, no Docker. Nothing is written under `/tmp`.
- No benchmark run in this branch: the recalibration is judged by the CI bench job.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `bench/**`
  - `test/sz-0b-bench.test.mjs`
  - `tmp/REPORT.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/**`, `host/**`, `packages/**`
  - `test/sz-0b-speed-gate.test.mjs`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `bench/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- `BR83-EX1` — **path** `bench/**` (owner path: `.github/CODEOWNERS` lists `bench/** @rhanka`).
  - Reason: the regression is entirely inside the bench measurement methods; `bench/**` cannot be avoided.
  - Impact: owner review is required on this PR, and the base copy of these judges judges the PR
    (§8.1), so the restored methods govern the run that validates the restoration.
  - Rollback: `git revert` of the bench commits restores the #89 methods; no data file or cap moves.
- `RECORDED` is untouched. Restoring the method whose output `RECORDED` records re-validates the reference;
  changing the method again requires re-recording, which the owner keeps frozen (OD14).
- subagent/agent: none
- conductor/owner: `acknowledge` — the method is restored to 038a6ab exactly, so no value is re-proposed.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/sz-0b-r` on `fix/sz-0b-recal`, from `main` (161317c).
  - [x] Read the 038a6ab methods (`git show 038a6ab:bench/workloads.mjs`, `:bench/run.mjs`) and the two
        commits that replaced them (37d90f7, 791c1f3).
  - [x] Declare `BR83-EX1` for `bench/**`.
  - [ ] Record the current CI void values in `tmp/REPORT.md`.
- [ ] **Lot 1 — Restore the RECORDED methods**
  - [ ] M2/M3a: per engine, one process, its own steady-state loop (20 discarded call iterations, GC, then
        samples until both 1,000 calls and 2 s), as 038a6ab's `warmProgram` did.
  - [ ] M1c: per sample, a fresh shell warmed by a different command, then the first exec of the target;
        one process per engine with 300 samples, as 038a6ab did.
  - [ ] Keep a round-robin order between engines (ours, base, ref per round) so thermal conditions are shared.
  - [ ] Comment why the method is pinned: `RECORDED` validity per §8.3, a method change needs a re-record.
  - [ ] Lot gate: `node --test test/sz-0b-bench.test.mjs`.
- [ ] **Lot 2 — Keep every other #89 improvement**
  - [ ] Base judges, entry containment, strict parser, pinned open-breach ceiling, report-only M1b, lockfile
        checks stay as they are; only the three timing methods move.
- [ ] **Lot 3 — Drop the BRANCH.md assertion**
  - [ ] Remove the `BRANCH.md` part of the threat-model test; keep the `bench.yml` header assertions.
- [ ] **Lot 4 — Pin the M1c method in a unit test**
  - [ ] With a fake engine: the timed call is the first exec of the target after one warm-up exec of a
        different command.
- [ ] **Lot N — Final validation**
  - [ ] `node --test test/sz-0b-*.test.mjs`
  - [ ] `make check-attribution ATTRIBUTION_RANGE=origin/main..HEAD`
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
