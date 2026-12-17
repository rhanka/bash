# Fix L15b-1 S2 (Y2) — flow sequence pairs in PR #269

## Objective
Parse scalar-key YAML sequence pairs and diagnose invalid pairs with the oracle's spans.

## Scope / Guardrails
- Work in tmp/plan-y2 on feat/l15b1-s2. Commit in the local clone with hooks enabled.
- Use make commit, English text and zero Python. Keep each commit within 150 lines outside cases.
- Retain bounded polling, depth and element accounting. Keep the PR within 1,000 lines outside cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md` (temporary)
  - `kernel/src/cmd/parts/y_flow.rs`
  - `test/cases/l15b1-s2/review-pairs.{case,snap}.json`
  - `test/parity/l15b1-s2.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - All other paths, including `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`,
    `LICENSE`, `size-budget.json`, `.track/**`, exclusions, sibling slices and bindings.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Declare BRxx-EXn under Feedback Loop with the reason, impact and rollback before any exception.

## Feedback Loop
No exceptions requested. Report outstanding differences to the conductor.

## Plan / Todo (lot-based)
- [ ] Measure the common PR base and probe the just-bash oracle.
- [ ] Fix sequence pairs and replay the recorded cases and limit tests.
- [ ] Verify both kernel configurations, release build, Node suites and size.
- [ ] Remove this scope before integration and verify the bundle.
