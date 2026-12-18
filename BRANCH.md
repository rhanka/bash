# Feature — L15a-1 S10 jq command

## Objective
Register jq over S9 and run the query core with shell arguments and sandbox input.
Follow L15a-1 §§4.3, 5.1–2, 6–9 on feat/l15a1-s10.

## Scope / Guardrails
- Work in tmp/plan-j10 and commit in its local clone with make commit and the message hook.
- English text, zero Python, no new dependencies or attribution.
- Split after CLI binding reads if the change exceeds 950 lines outside cases.
- Report registration against +32,000 raw and +11,300 gzip bytes. Leave budgets unchanged.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`, `kernel/src/cmd/jq.rs`, CLI integration under `kernel/src/cmd/jq_core/**`
  - `test/registry/jq.json`, `test/cases/l15a1-s10/**`
  - `test/parity/l15a1-s10.test.mjs`, `test/l15a1-s10.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `spec/**`, `size-budget.json`
  - Other slices, generated files, shared registry machinery, exclusions and divergence records
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Shared kernel paths listed in §3, including limits, inputs and VFS
- **Exception process**:
  - Record BR15a-EXn below with rationale, impact and rollback before any exception.

## Feedback Loop
No S10 case directory exists in either reference. Record groups 34–41 via the oracle.

## Plan / Todo (lot-based)
- [ ] Compare main and S9, record missing groups and verify hashes.
- [ ] Scan options and bindings, acquire input and stage results before flush.
- [ ] Run both release suites, build, strict replay, registry and size checks.
- [ ] Hand off the bundle and report for CI and review.
