# Chore: Cap local test concurrency at two workers

## Objective

Cap full local Node test runs at two workers to limit fleet RAM usage. Keep suite runs at one worker.

## Scope / Guardrails

- Branch `chore/local-test-concurrency-2` in `tmp/fix-test-concurrency`, based on `cc6348255a`.
- Use JavaScript, Node built-ins, and `node:test`. Keep all new text in English.
- Verification is limited to the specified Node syntax checks, runner test file, and Git diff and status checks. No Cargo, rustc, WASM, browser, network, or Python execution. No commits, pushes, or attribution trailers.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `tools/run-tests.mjs`
  - `test/runner.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - All other tracked paths, including `tools/ci-check.sh`, `.github/**`, `package.json`, `Makefile`, and `dist/**`.
- **Conditional Paths (allowed only with an explicit exception)**:
  - None.
- **Exception process**:
  - Record an approved `BRxx-EXn` exception with its reason, impact, and rollback in the Feedback Loop before changing a protected path.

## Feedback Loop

- No tracked scope exceptions. The requested report is under the ignored `tmp/` directory.

## Plan / Todo (lot-based)

- **Baseline and constraints.** Confirm the branch, base, and allowed paths.
- **Runner change.** Cap full local runs at two workers and check the no-argument invocation with a fake Node executable.
- **Final validation.** Check JavaScript syntax, run `test/runner.test.mjs` with two workers, check the diff and status, and write the local report.
