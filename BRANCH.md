# Fix: L16a-1 A5 gzip function size

## Objective
Keep gzip, gunzip and zcat behaviour intact while returning the named core
to at most 21 functions above 6000 bytes and 266 drop_in_place functions.

## Scope / Guardrails
- PR #274, feat/l16a1-s5, local clone under tmp/plan-a5.
- Use the shared release targets, selective staging and attribution hook.
- Preserve the existing codecs, limits, test cases and command registration.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/deflate.rs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `.track/**`, tests, judges and all unlisted paths.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Record BRxx-EXn with rationale, impact and rollback before an exception.

## Feedback Loop
- Report size measurements and remaining gate failures to the conductor.

## Plan / Todo (lot-based)
- [x] Merge origin/main and identify the oversized A5 function.
- [ ] Keep the DEFLATE polling helpers separate in the named core.
- [ ] Run both release library suites, build, size checks and targeted Node tests.
- [ ] Retire this temporary scope and verify the fast-forward bundle.
