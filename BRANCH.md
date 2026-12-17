# Test: ABI reserve headroom (L1b)

## Objective
Keep the stdout reserve and memory-limit diagnostic tests under real heap pressure as
the command registry grows. Measure main and the tree and hash command merges.

## Scope / Guardrails
- Work in `tmp/fix-abi` on `test/abi-reserve-headroom`. Commit only in the lane clone.
- Keep the 16 KiB first drain, the complete 200,000-byte payload and the limit assertions.
- Release builds only. Use the shared target and the focused Node suite. Zero Python.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `test/l1b-kernel.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `docker-compose*.yml`
  - `Dockerfile*`
  - `host/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/**` only for a demonstrated kernel regression.
- **Exception process**:
  - Record a BRxx-EXn reason, impact and rollback in Feedback Loop before expanding scope.

## Feedback Loop
No exceptions requested.

## Plan / Todo (lot-based)
- **Lot 0 — Baseline** Measure the pre-fill usage and Wasm memory in all three builds.
- **Lot 1 — L1b** Derive pressure from the observed heap state and verify both paths.
- **Lot 2 — Validation** Build and run the L1b file on the branch and both uncommitted
  merges. Compare gzip size and R4 counts, verify the bundle and report results.
