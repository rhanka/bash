# Feature — L15a-1 S7 jq definitions, calls and folds

## Objective
Implement J7 on feat/l15a1-s7 over S6 under L15a-1 §§4.2, 5.3–5.5 and 7.
Keep jq test-only until S10. The core stop line is 0 bytes raw and gzip-9.

## Scope / Guardrails
- Work in tmp/plan-j7 and commit through its local clone with make commit and the message hook.
- English text, zero Python, no new dependencies or attribution.
- Split before folds if the change would exceed 950 lines outside cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/jq_core/**` for S7 parser, evaluator, limits and native tests
  - `test/cases/l15a1-s7/**` for oracle groups 22–25
  - `test/parity/l15a1-s7.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `spec/**`, `size-budget.json`
  - Registry, CLI, divergence records, exclusions and all other slice evidence
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Shared kernel paths listed in §3, including limits, inputs and VFS
- **Exception process**:
  - Record BR15a-EXn below with rationale, impact and rollback before any exception.

## Feedback Loop
No scope exceptions. Neither reference branch carries S7 fixtures. Record missing pairs via the oracle.

## Plan / Todo (lot-based)
- [ ] Compare main and S6, record cases, verify hashes.
- [ ] Implement definitions, scoped calls, builtin continuations and call limits.
- [ ] Apply the pattern matcher to reduce and foreach.
- [ ] Run both release library suites, native replay, build, parity and size checks.
- [ ] Hand off the bundle and report for CI and review.
