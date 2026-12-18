# Feature — L15a-1 S6 jq bindings, patterns and labels

## Objective
Implement J6 on feat/l15a1-s6 over S5b. Follow L15a-1 §§4.2, 5.3–5.5 and 7.
Keep jq test-only until S10. The core stop line is 0 bytes raw and gzip-9.

## Scope / Guardrails
- Work in tmp/plan-j6 and commit through its local clone with make commit and the message hook.
- English text, zero Python, no new dependencies or attribution.
- Split at pattern and alternative matching if the change would exceed 950 lines outside cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/jq_core/**` for S6 parser, evaluator and native tests
  - `test/cases/l15a1-s6/**` for oracle groups 19–21
  - `test/parity/l15a1-s6.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `spec/**`, `size-budget.json`
  - Registry, CLI, divergence records, exclusions and all other slice evidence
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Shared kernel paths listed in §3, including limits, inputs and VFS
- **Exception process**:
  - Record BR15a-EXn below with rationale, impact and rollback before any exception.

## Feedback Loop
No scope exceptions. Review B1 covers adjacent optional filters and spaced pattern
alternatives. Keep the S5b signed-call fix and verify both uses of `?` followed by `//`
against just-bash 3.6.0, including malformed separators.

## Plan / Todo (lot-based)
- [ ] Compare main and S5b, record cases, verify hashes.
- [ ] Add scoped bindings, label rollback and distinct breaks.
- [ ] Match nested patterns and alternatives with bounded continuations.
- [ ] Run both release library suites, native replay, build, parity and size checks.
- [ ] Hand off the bundle and report for CI and review.
