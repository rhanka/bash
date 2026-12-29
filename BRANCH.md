# Fix BC2 alias coverage dispatch targeting

## Objective

Resolve Track bug `01MB0ZDHKES3W0EBBZYMZ46RCX`. Record the coverage reorder endpoint when the alias's target command dispatches, including when the target expands into another alias.

## Scope and guardrails

- Branch `fix/bc2-alias-dispatch-target-key` in `tmp/fix-bc2-alias-target`, based on `fix/bc2-coverage-yield` at `092a164386`.
- The shipped build has BC2 disabled. Expected shipped size delta is `0/0/0` bytes (total gzip, total Brotli, cold gzip).
- Local verification is static. Zero local Cargo or Wasm builds, zero Python, and zero new runtime dependencies.
- Leave changes uncommitted in the worktree for cross-family review.

## Branch scope boundaries

- **Allowed Paths**
  - `BRANCH.md`
  - `kernel/src/fiber/bc2/alias_err.rs`
  - `tmp/REPORT-fix-bc2-alias-target.md` (ignored local report)
- **Conditional Paths**
  - `kernel/src/fiber/bc2/alias.rs` for the shared target key and parent chain matching.
  - `kernel/src/fiber/bc2/dispatch.rs` to pass the dispatch key.
  - `kernel/src/fiber/bc2/alias_tests.rs` or `kernel/src/fiber/bc2/tests.rs` for a targeted regression test.
- **Forbidden Paths**
  - All other paths, including workflow files and default-build source.
