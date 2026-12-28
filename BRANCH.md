# Feature — Verify and share asset compilation

## Objective
Lot 5a on `feat/lazy-assets-verify` starts from `origin/main` at `06ca847161`.
Verify decoded WebAssembly assets and share compiled modules within one trusted manifest.

## Scope / Guardrails
- Worktree `tmp/lazy-lot5a-assets`. Apache-2.0. English source and documentation.
- Use native Node checks for this lot. No dependencies, builds, commits or pushes.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `host/lazy/assets.js`
  - `host/lazy/verify.js`
  - `test/lazy/assets.test.mjs`
- **Forbidden Paths (must not change in this branch)**
  - `host/core/**`, `host/browser.js`, `kernel/**`, `tools/**`
  - `package.json`, `size-budget.json`, `.track/**`, `Makefile`, `LICENSE`
  - `.githooks/**`, `.github/workflows/**`, `docker-compose*.yml`, `Dockerfile*`, `harness.profile.json`
  - Every tracked path outside the allowlist.
- **Conditional Paths** — none.
- **Exception process** — record a BRxx-EXn with reason, impact and rollback in the feedback loop before requesting any scope change.

## Feedback Loop
No exceptions requested.

## Plan / Todo (lot-based)
- [x] Confirm branch, base and scope.
- [x] Lot 5a — bound and verify bytes, check module interfaces and share preparation.
- [x] Exercise the resolver with in-memory modules and local streams.
- [ ] Full integration and CI remain outside this lot.
