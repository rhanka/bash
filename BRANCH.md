# Spec: Split slice L6a-1 into L6a-1a and L6a-1b

## Objective
Amend `spec/lots/L6a.md` only: split slice `L6a-1` into `L6a-1a` (the
`declare`/`typeset` scope PR #99 ships) and `L6a-1b` (the declaration
completion), each with its own case list, unit-test floor, size cap and
gate, and record the change as Amendment A1 in the errata list (§10).

## Scope / Guardrails
- Scope limited to the L6a lot spec; no code change.
- Make-only workflow; branch work in worktree `tmp/spec-l6a-split`.
- Commits via a local clone bundle; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `spec/lots/L6a.md`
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
  - `test/**`
  - `DIVERGENCES.md`
  - `size-budget.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `plan/PLAN_BASH_SANDBOX_V1.md` (only if the lot index listed slices; it lists the lot only, so it stays unchanged)
- **Exception process**:
  - Declare exception ID `BR06aS-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception used.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/spec-l6a-split` on `spec/l6a-split`.
  - [x] Confirm scope boundaries and declare `BR06aS-EXn` exceptions if needed (none).
- [x] **Lot 1 — Split L6a-1 in the spec**
  - [x] Amend §2.4 with `L6a-1a` and `L6a-1b` (§2.4.1) and the exit criteria in §2.1 and §6.
  - [x] Align §4.1, §5, §7, §8 and §9.3 labels, and record Amendment A1 in §10 with the measured size rationale.
  - [x] Lot gate: `node tmp/check-amend.mjs` (case, test and cap cross-checks).
- [x] **Lot 2 — GPT review fixes (Amendment A2)**
  - [x] Apply every `CHANGES-REQUIRED` item of `review-l6a-split-gpt.out.md` to `spec/lots/L6a.md` only and record it as Amendment A2 in §10.
  - [x] Lot gate: `node tmp/check-fix.mjs` (review-item, count, cap and cross-reference checks).
- [x] **Lot 3 — GPT round-2 review fixes (Amendment A3)**
  - [x] Apply every `CHANGES-REQUIRED` item of `review-l6a-split-r2-gpt.out.md` to `spec/lots/L6a.md` only and record it as Amendment A3 in §10.
  - [x] Lot gate: `node tmp/check-fix2.mjs` (round-2 review-item and cross-reference checks).
- [x] **Lot 4 — GPT round-3 review fixes (Amendment A4)**
  - [x] Apply every `CHANGES-REQUIRED` item of `review-l6a-split-r3-gpt.out.md` to `spec/lots/L6a.md` only and record it as Amendment A4 in §10.
  - [x] Lot gate: `node tmp/check-fix3.mjs` (round-3 review-item and cross-reference checks).
- [ ] **Lot N — Final validation**
  - [x] `node tools/build.mjs`
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
