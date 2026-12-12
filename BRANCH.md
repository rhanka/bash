# Spec: SZ-BC feasibility test of a bytecode substrate

## Objective
Write `spec/lots/SZ-BC.md`, the specification of the feasibility experiment requested by the owner decision of
10/12 (20:20): a vertical slice, the substrate and bytecode architecture to prototype, the measurement
protocol, the go/no-go thresholds, the builder lots and the open questions.

## Scope / Guardrails
- Scope limited to the new lot spec; no code change, no change to any existing spec.
- Make-only workflow; branch work in worktree `tmp/spec-bytecode`.
- Commits via `make commit`, at most 150 changed lines each; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English. Not pushed by this lane; delivered as `tmp/lane.bundle`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `spec/lots/SZ-BC.md`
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
  - `test/**`
  - `DIVERGENCES.md`
  - `size-budget.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `spec/lots/SZ.md` (amended only after the owner decides on the SZ-BC verdict; unchanged here)
  - `plan/PLAN_BASH_SANDBOX_V1.md` (lot index; unchanged here)
- **Exception process**:
  - Declare exception ID `BR00-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception used.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/spec-bytecode` on `spec/sz-bytecode-feasibility`.
  - [x] Read the inputs: SZ-MAP, the strategy prompt and its two answers, `kernel/src`, `spec/lots/SZ.md`.
- [x] **Lot 1 — Write the lot spec**
  - [x] Sections 1–4: lane rules, position, vertical slice, architecture to prototype.
  - [x] Sections 5–7: measurement protocol, thresholds, builder lots.
  - [x] Sections 8–11: isolation, points to confirm, risks, owner questions.
  - [x] Lot gate: `make check-attribution ATTRIBUTION_RANGE=main..HEAD`; every commit at most 150 lines.
- [x] **Lot 2 — Revision 2 after the first review of PR #142**
  - [x] Rebuild the experiment on spike C0 (`sh2`, PR #95) and spike B1 (PR #93); no new prototype crate.
  - [x] Address the blocking findings B1 to B10 of the review.
  - [x] Lot gate: `make check-attribution ATTRIBUTION_RANGE=main..HEAD`; every commit at most 150 lines.
- [x] **Lot 3 — Revision 3 after the second review of PR #142**
  - [x] Address the blocking findings B1 to B9: whole-module sizes, native and program builds, quanta and
        tested effects, bounded closure, paired engines, per-track verdict, lot dependencies, side effects.
  - [x] Lot gate: `make check-attribution ATTRIBUTION_RANGE=main..HEAD`; every commit at most 150 lines.
- [x] **Lot 4 — Revision 4 after the third review of PR #142**
  - [x] Address the blocking findings B1 to B7: Z1 without the stage D saving, retained program machinery
        and one chain map, composite work bound, paired heap sampler, stopped tracks without verdict, fit
        tag and judged adversarial set, program hold-out denominators and added primitives.
  - [x] Lot gate: `make check-attribution ATTRIBUTION_RANGE=main..HEAD`; every commit at most 150 lines.
- [x] **Lot 5 — Revision 5 after the fourth review of PR #142**
  - [x] Address the six partial findings B1, B2, B3, B4, B6 and B7: two-sided hold-out for a fail of Z1,
        shared probe without dedicated opcodes, work limit per command charge and yield discipline,
        sampler on both counters with exec-owned bytes, byte identity without fallback, `dF` against a
        control under the same map; editorial correction of 6.2.
  - [x] Lot gate: `make check-attribution ATTRIBUTION_RANGE=main..HEAD`; every commit at most 150 lines.
- [x] **Lot 6 — Revision 6 after the fifth review of PR #142**
  - [x] Address the blocking finding B8: freeze tag and lot BC-10 conditional on the complete tracks,
        stop and skip records for the lots that do not run, section 6 evaluated for complete tracks only.
  - [x] Lot gate: `make check-attribution ATTRIBUTION_RANGE=main..HEAD`; every commit at most 150 lines.
- [ ] **Lot N — Final validation**
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
