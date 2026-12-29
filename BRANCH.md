# Fix: Reconcile A0 compile-log analysis with Cargo -vv

## Objective

Validate target panic and size optimization flags against the Rust 1.96.0 Cargo logs from GitHub Actions run 52454017236.

## Scope / Guardrails

- Branch `build/reconcile-a0-vv`, based on `f337d0dc5c`, in worktree `tmp/fix-a0-m2`.
- Use JavaScript and Node's built-in test runner. Treat the archived logs as read-only.
- Run a single suite with `--test-concurrency=2` when `free -m` reports more than 8000 MB available.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `tools/size-trials/std.mjs`
  - `test/std-trial.test.mjs`
  - `test/size-trials-ci.test.mjs`
- **Allowed local report**
  - `tmp/REPORT-fix-a0-m2.md`
- **Forbidden Paths**
  - All other paths.
- **Conditional Paths**
  - None.

## Feedback Loop

- The archived logs show the release profile panic flag preceding the target RUSTFLAGS override on the abort arm.

## Plan / Todo

- [x] Confirm the branch, base, and archived log patterns.
- [x] Filter for target Rust compiler invocations and validate the ordered abort override.
- [x] Cover host invocations and accepted and rejected panic sequences with synthetic logs.
- [x] Complete Node and Git checks and record the archived log results in the local report.
