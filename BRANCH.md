# Integration: Parity merge train 2

## Objective
Merge the remaining approved parity branches onto the main branch after PR #136.

## Scope / Guardrails
- Work and commit in the lane clone with the repository commit hook enabled.
- Preserve both approved intents and verify the combined tree using the shared Rust targets.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**: approved lot paths and the kernel, specifications, and tests directly affected by integration.
- **Forbidden Paths (must not change in this branch)**: `size-budget.json`, `tools/size-gate.mjs`, `.track/**`, `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`.
- **Conditional Paths**: none.
- **Exception process**: record any authorized scope exception with rationale, impact, and rollback in the feedback loop.

## Feedback Loop
- Record resolutions, skipped branches, and validation in the lane report.

## Plan / Todo (lot-based)
- [ ] Lot 0 — establish the main baseline.
- [ ] Lot 1 — merge approved branches with their original ancestry.
- [ ] Lot 2 — build, run kernel and parity tests, measure size, and verify the bundle.
