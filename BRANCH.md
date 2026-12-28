# Chore: Freeze help and coverage inventories

## Objective
Lot B0 on `chore/size-inventory` freezes source byte counts and coverage ID order at
`origin/main` (`06ca847161`). These independent compression measurements do not
predict marginal Wasm savings.

## Scope / Guardrails
- Apache-2.0. English text and Node built-ins only.
- Worktree `tmp/lazy-lot-b0-inventory`. Source checks only. No builds, commits or pushes.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `tools/size-trials/inventory.mjs`
  - `test/size-inventory.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/**`, `host/**`, `tools/build.mjs`, `tools/size-gate.mjs`, `size-budget.json`
  - `package.json`, `.track/**`, `Makefile`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `docker-compose*.yml`, `Dockerfile*`, `harness.profile.json`
  - Every other tracked path outside the allowlist.
- **Conditional Paths**: None.
- **Exception process**: Record a `BRxx-EXn` reason, impact and rollback in Feedback Loop
  and obtain owner approval before expanding scope.

## Feedback Loop
No exceptions.

## Plan / Todo (lot-based)
- [x] Confirm base, worktree and scope.
- [x] B0 — Decode help, pages, command specifications and coverage names in memory.
- [x] Freeze byte counts, digests, ID order and rejection of unsupported expressions.
- [x] Validate both modules with `node --check`, run `node --test test/size-inventory.test.mjs`
  and inspect `git diff --check` and `git status --short`.
