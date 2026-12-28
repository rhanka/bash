# Build: Cut jq/yq and prove the slot map

## Objective

Implement and test the standalone jq/yq split pilot with the pinned v132 splitter, post-split slot and interface proofs, and a trusted asset manifest.

## Scope / Guardrails

- Branch `build/lazy-split-cut` in `tmp/lazy-lot3c-split`, based on Lot 2 at `46af647ad4`, which includes Lots 3a and 3b at `a05987748d`.
- Apache-2.0. English source and documentation. Node built-ins only. No commits, pushes, or kernel builds in this worktree.
- Required shipped-artifact delta is `0/0/0` (total gzip, total Brotli, cold gzip). The pilot uses ignored staging paths and its own CI entry point.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `tools/lazy/split.mjs`
  - `tools/lazy/audit.mjs`
  - `tools/lazy/manifest.mjs`
  - `tools/lazy/ci.mjs`
  - `test/lazy/split.test.mjs`
  - `test/lazy/audit.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - Every tracked path outside the allowlist, including `kernel/**`, `host/**`, `.github/**`, and `.track/**`.
  - `tools/build.mjs`, `tools/wasm-sections.mjs`, `tools/lib.mjs`, `tools/fetch-tools.mjs`, `tools/pins.json`, `tools/components.json`, `tools/size-gate.mjs`, and `size-budget.json`.
  - `package.json`, `Makefile`, `LICENSE`, `.githooks/**`, `docker-compose*.yml`, `Dockerfile*`, and `harness.profile.json`.
- **Conditional Paths (require an explicit exception)**:
  - None.
- **Exception process**:
  - Record an approved exception ID, reason, impact, and rollback in the Feedback Loop before editing a protected path.

## Feedback Loop

- No scope exceptions.

## Plan / Todo (lot-based)

- **Baseline and constraints**. Confirm the Lot 2 base, inherited closure tooling, and branch scope.
- **Lot 3c**. Stage the cut, prove the exact slot map and secondary imports, and generate the trusted manifest.
- **Final validation**. Check JS syntax, run the network-free fixtures, and verify the diff and branch scope.
