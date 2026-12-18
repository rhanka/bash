# Feature — L15a-1 S8 jq updates and selector walk

## Objective
Implement J8 on feat/l15a1-s8 over S7 under L15a-1 §§4.2, 5.3–5.6 and 7.
Keep jq test-only until S10. The core stop line is 0 bytes raw and gzip-9.

## Scope / Guardrails
- Work in tmp/plan-j8 and commit through its local clone with make commit and the message hook.
- English text, zero Python, no new dependencies or attribution.
- Split before iteration and compounds if the change would exceed 950 lines outside cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/jq_core/**` for S8 parser, selector walk, evaluator and native tests
  - `test/cases/l15a1-s8/**` for oracle groups 26–30
  - `test/parity/l15a1-s8.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `spec/**`, `size-budget.json`
  - Registry, CLI, divergence records, exclusions and all other slice evidence
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Shared kernel paths listed in §3, including limits, inputs and VFS
- **Exception process**:
  - Record BR15a-EXn below with rationale, impact and rollback before any exception.

## Feedback Loop
No scope exceptions. Neither reference branch carries S8 fixtures. Record missing pairs via the oracle.

## Plan / Todo (lot-based)
- [ ] Compare main and S7, record cases, verify hashes.
- [ ] Implement right-associative updates and metered immutable selector writes.
- [ ] Cover iteration, compound operators, limits and yielding.
- [ ] Run both release library suites, native replay, build, parity and size checks.
- [ ] Hand off the bundle and report for CI and review.
