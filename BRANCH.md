# Docs: LA1 agent slice lot spec

## Objective
Specify LA1, the first end-to-end shell slice for the agent loop and code mode (lot 2 of the simple-loop framing), and record the owner decisions of 2026-12-03 in Track.

## Scope / Guardrails
- Scope covers the LA1 lot spec, its Room 1 parity fixtures and the existing Track decisions.
- Branch work in worktree `tmp/lot-specs-la1`.
- No AI/agent attribution (hook + CI). Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `spec/lots/LA1.md`
  - `test/cases/la1/*.case.json`
  - `test/snapshots/la1/*.snap.json`
  - `.track/**`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/**`, `host/**`, `wit/**`, `test/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- none

## Plan / Todo (lot-based)
- [x] **Lot 1 — Spec**: `spec/lots/LA1.md` (Room 1 design lane; similarity check 0.4% of 12-gram runs against the reference tree).
- [x] **Lot 2 — Track**: item LA1; owner decisions 2026-12-03 (strict just-bash parity for the slice; L7a Model B).
- [ ] **Lot 3 — Final validation**: `make check`; review approve on the final commit; remove `BRANCH.md` in the last commit before merge.
