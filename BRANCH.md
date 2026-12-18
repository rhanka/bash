# Feature — L15b-1 S7 yq registration

## Objective
Register yq as a standard command, connect the shared jq evaluator to YAML and JSON,
and replay the recorded L15b-1 cases with terminal limit checks.

## Scope / Guardrails
- Work in tmp/plan-y7 on feat/l15b1-s7. Commit in the lane clone with the message hook.
- English text, zero Python, no new dependencies or attribution.
- Measure core growth against main, J10 and the merged prerequisites. Stop at +13,600 B gzip.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`, `kernel/src/cmd/yq.rs`, `test/registry/yq.json`
  - `test/l15b1-s7.test.mjs`, `test/parity/l15b1-s7.test.mjs`, `kernel/tests/l15b1-s7.rs`
  - `test/cases/l15b1-s7/**` from origin/spec/remaining unchanged
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `spec/**`, `size-budget.json`, `.track/**`
  - Other command rows, generated files, exclusions and divergence records
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Shared kernel module visibility and parser continuation
- **Exception process**:
  - Record BR15b-EXn with rationale, impact and rollback before applying any exception.

## Feedback Loop
- Keep the parser refactoring from J10 and the Y5 path grouping fix and regression test
  when resolving the prerequisite merges. Keep the main budget unchanged.

- Blocked at the size review. The isolated registration probe adds 33,340 B gzip before
  full help against 13,600 B planned. R1 starts at 50 and R6 rises from 20 to 22.
- J10 hides cmd::jq_core outside tests and removed json::Parts and json::build, which
  the merged adapters call. Shared fixes require a scope decision. No exception applied.
- This branch carries the recording and tests only. The command suite activates at registration.

## Plan / Todo (lot-based)
- [x] Lot 0 — Merge Y5 and main and identify paired size baselines.
- [ ] Lot 1 — Register the frame and replay the recorded inputs.
- [ ] Lot 2 — Check release library tests, WASM, parity, limits, registry and size rules.
