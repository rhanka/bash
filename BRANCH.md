# Docs: L7a and L12 lot specs

## Objective
Specify lot L7a (VFS completion, link Model B validated by the owner on 2026-12-03, divergence V15) and lot L12 (benchmark and perf regression gate).

## Scope / Guardrails
- Scope limited to the L7a and L12 lot specs.
- Branch work in worktree `tmp/lot-specs-w6`.
- No AI/agent attribution (hook + CI). Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `spec/lots/L7a.md`
  - `spec/lots/L12.md`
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
- BR06-EX1 permits `test/snapshots/l7a/cases.jsonl` to carry the exact Room-1 cases alongside the specs. It adds test data only. Revert the file with the corresponding spec change to roll back.

## Plan / Todo (lot-based)
- [x] **Lot 1 — Specs**: L7a (Model B update; similarity 2.6%, public API signatures) and L12 (review findings fixed).
- [x] **Lot 2 — Track**: the L7a decision is recorded on the LA1 spec branch (PR #31).
- [ ] **Lot 3 — Final validation**: `make check`; review approve on the final commit; remove `BRANCH.md` in the last commit before merge.
