# Build: Verify feature-aware relocation decoding

## Objective
Prepare the panic relocation proof for tail calls and extended constants on
`build/strip-panic-relocs-features`, based on `origin/main` at `06ca847161` (Apache-2.0).
Preserve baseline bytes and leave build features unchanged.

## Scope / Guardrails
- Worktree `tmp/lazy-lot-c0-relocs`. Use Node built-ins and synthetic core modules.
- Keep build and release gates in the Make workflow. Local C0 checks use Node and Git.
- No commits or pushes in this lot. Keep all new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `tools/strip-panic-relocs.mjs`
  - `test/strip-panic-relocs.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/**`, `host/**`, `tools/build.mjs`, `tools/components.json`, `tools/size-gate.mjs`
  - `size-budget.json`, `package.json`, `.track/**`, `Makefile`, `LICENSE`
  - `.githooks/**`, `.github/workflows/**`, `docker-compose*.yml`, `Dockerfile*`, `harness.profile.json`
  - Every other tracked path outside the allowlist.
- **Conditional Paths** — none.
- **Exception process** — record a `BRxx-EXn` with reason, impact and rollback in the feedback loop and obtain owner approval before expanding scope.

## Feedback Loop
No exceptions requested.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline and constraints** — confirm the branch, base and scope. Capture baseline fixture outputs.
- [x] **Lot C0 — Decoder** — check tail calls, initializer arithmetic, reachability and relocation consistency.
- [x] **Lot C0 — Validation** — check syntax, run the relocation suite, compare baseline bytes and inspect the Git diff and status.
