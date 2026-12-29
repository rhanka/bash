# Fix BC2 coverage slice yield

## Objective

Resolve Track bug `01MB0J1Y8PVWEVY63F7QKTS95E`. Yield the current BC2 slice when coverage reaches 4,096 hits and let the next ready poll continue with retained hits.

## Scope and guardrails

- Branch `fix/bc2-coverage-yield` in `tmp/fix-bc2-cov-yield`, based on `origin/main` at `963ba66628`.
- Scope is the BC2 coverage yield and bounded polling in the alias coverage regression tests.
- Expected shipped size delta is `0/0/0` bytes (total gzip, total Brotli, cold gzip). The production changes require `bc2`, which is off in the default build.
- The work stays in this worktree. Validation here uses source inspection and Node built-ins. All new text is in English and there are zero new runtime dependencies.

## Branch scope boundaries

- **Allowed Paths**
  - `BRANCH.md`
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/alias_tests.rs`
  - `tmp/REPORT-fix-bc2-cov-yield.md` (ignored local report)
- **Forbidden Paths**
  - All other paths, including `wit/`, `kernel/src/glue/`, `host/`, `tools/`, `package.json`, `size-budget.json`, and `.github/workflows/`.
- **Conditional Paths**
  - None.

## CI gates

- Run `bc2-probe` on this branch for `coverage_fatal_unwind_matches_drained_schedules`. Run `coverage_drains_during_alias_execution_match_undrained` with `bc2` as well, since the probe selects only the fatal test.
- Run the default `check`, `bench`, and `size-gate`. Use the default CI builds to verify the shipped artifacts and measure size.
