# Feature — L15a-1 S9 jq path operations

## Objective
Implement J9 on feat/l15a1-s9 over S8 under L15a-1 §§4.2, 5.6 and 7.
Round 1 covers recursive path extraction and grouped selectors in path and del.
Keep jq test-only until S10. The core stop line is 0 bytes raw and gzip-9.

## Scope / Guardrails
- Work in tmp/plan-j9 and commit through its local clone with make commit and the message hook.
- English text, zero Python, no new dependencies or attribution.
- Split before deletes if the change would exceed 950 lines outside cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/jq_core/**` for path calls, parser grouping, selector reuse and native tests
  - `test/cases/l15a1-s9/**` for oracle groups 31–33
  - `test/parity/l15a1-s9.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `spec/**`, `size-budget.json`
  - Registry, CLI, divergence records, exclusions and all other slice evidence
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Shared kernel paths listed in §3, including limits, inputs and VFS
- **Exception process**:
  - Record BR15a-EXn below with rationale, impact and rollback before any exception.

## Feedback Loop
No scope exceptions. Neither reference branch carries S9 fixtures. Record missing pairs via the oracle.

## Plan / Todo (lot-based)
- [ ] Replay round 1 cases and check fuel, limits and the S8 core comparison.
- [ ] Compare main and S8, record cases, verify hashes.
- [ ] Implement path extraction, getpath and setpath through the metered evaluator.
- [ ] Cover del and delpaths, limits and yielding.
- [ ] Run both release library suites, native replay, build, parity and size checks.
- [ ] Hand off the bundle and report for CI and review.
