# Feature: L6a-4 stream input builtins

## Objective
Implement read, mapfile, and readarray and verify the final L6a slice against the recorded oracle.

## Scope / Guardrails
- Apply spec/lots/L6a.md and the conductor's lane brief.
- Commit in the lane clone using the repository hooks and measure the release Wasm.
- Zero Python. All new text is in English.

## Branch Scope Boundaries
- **Allowed Paths**: BRANCH.md, kernel/src/fiber.rs, kernel/src/fiber/{vm,read_builtin,read_tests,fdtab,subst,array}.rs, test/cases/l6a/**, test/parity/{l6a.test.mjs,exclusions.json}, test/l6a-{caps,coverage,security,perf,fuzz}.test.mjs, DIVERGENCES.md.
- **Forbidden Paths**: host/**, wit/**, tools/**, Makefile, package.json, kernel/src/limits.rs, .github/workflows/**, .githooks/**, LICENSE, size-budget.json.
- **Conditional Paths**: none.

## Feedback Loop
- The brief delegates Room 1 snapshot recording and divergence registration.
- The main merge retains main's V42 and renumbers the stacked unset row as V54.

## Plan / Todo
- [x] Merge origin/main and declare the slice scope.
- [ ] Record the slice's oracle cases and register decided divergences.
- [ ] Implement descriptor reads and transactional stream assignments.
- [ ] Verify scoped Rust and parity suites, release build and size gate, then bundle the branch.
