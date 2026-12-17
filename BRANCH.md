# Fix yq option parsing for L15b-1 S1 (Y1)

## Objective
Resolve the five PR 248 review findings and verify the remaining option forms
against just-bash 3.6.0 with native scanner tests and recorded cases.

## Scope / Guardrails
- Use the local clone in tmp/plan-y1, the shared target and make commit with the hook.
- Keep Y1 test-only until registration. No shipped growth or new dependencies.
- Use English and no attribution trailers. No Python.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/y_format.rs`
  - `test/cases/l15b1-s1/*`
  - `test/parity/l15b1-s1.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `.track/**`, `spec/**`, other slices and all unlisted files
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None planned.
- **Exception process**:
  - Record BRxx-EXn, reason, impact and rollback before any exception.

## Feedback Loop
- Owner requested additional oracle cases for this review. Y7 owns shell registration.

## Plan / Todo (lot-based)
- [ ] Measure the PR base and probe option forms.
- [ ] Correct the scanner and replay regression cases at bounded fuel.
- [ ] Check both release library suites, build and run targeted Node tests.
- [ ] Check size and attribution, remove temporary scope and verify the bundle.
