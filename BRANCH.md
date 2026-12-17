# Spec — Complete the v1 command inventory

## Objective
Measure the registry gap through the pinned adapter. Publish builder contracts, dispatch order,
loopback fixture and immutable evidence before any implementation.

## Scope / Guardrails
Use the spec-remaining worktree, local tmp/ and make commit. English text, no external
dependencies, no reference sources, no attribution trailers. Implementation has separate branches.

## Branch Scope Boundaries
- **Allowed Paths**
  - `BRANCH.md`
  - `spec/lots/{REMAINING-PLAN,L6b-3,L9c,L15b-1,L15b-2,L15b-3,L16a-1,L16b,L16d}.md`
  - `test/cases/{l6b3,l9c,l15b1,l15b2,l15b3,l16a1,l16b,l16d}-s*/**`
  - `test/fixtures/l16b/loopback.mjs`
- **Forbidden Paths**
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `docker-compose*.yml`, `Dockerfile*`, `kernel/**`, `host/**`
- **Conditional Paths**
  - `DIVERGENCES.md`, `size-budget.json`
- **Exception process** — record BRxx-EXn with reason, impact and rollback before any exception.

## Feedback Loop
No exceptions. The conductor handles owner decisions and removes this file before merge.

## Plan / Todo
- [x] Establish baseline and policy.
- [x] Record and verify cases, check graph and line caps.
- [x] Verify 146 snapshot pairs, the 66-row dependency graph and both branch histories for handoff.
