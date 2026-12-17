# Fix L9c S5 du child ordering

## Objective
Resolve the remaining round-two finding on PR #229. Match the approved tree
ordering rule for control bytes and preserve printable ASCII order.

## Scope / Guardrails
- Work in tmp/plan-l5 on feat/l9c-s5 and commit in tmp/lane-clone with the hook enabled.
- Use clean-room Rust and the black-box parity recorder. Keep all text in English.
- No Python or new dependencies. Report the core gzip and R4 deltas.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/du.rs`
  - `test/cases/l9c-s5/35-controls.case.json`
  - `test/cases/l9c-s5/35-controls.snap.json`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `.track/**`, existing cases, exclusions and other commands.
  - All paths outside the allowed list.
- **Conditional Paths (allowed only with explicit exception)**:
  - None requested.
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before changing scope.

## Feedback Loop
- Report any scope or size issue to the conductor.

## Plan / Todo (lot-based)
- [ ] Lot 0 — Measure the reviewed head and confirm the two failing examples.
- [ ] Lot 1 — Fix du ordering and add the recorded control-byte regression.
- [ ] Lot 2 — Run release library tests in both configurations, build, replay
      parity, run the requested Node suites and remove this scope before delivery.
