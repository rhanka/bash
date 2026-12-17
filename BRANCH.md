# Feature — Bounded gzip decoder for L16a-1 S1

## Objective
Implement the shared gzip input kernel from the committed L16a-1 spec and compare it to the
pinned zcat cases without exposing any shell commands.

## Scope / Guardrails
Use the fix-220 worktree and its tmp/lane-clone on feat/l16a1-s1, pinned tools and make commit with hooks.
No reference or adapter code, no external dependency or host imports.

## Branch Scope Boundaries
- **Allowed Paths**
  - `BRANCH.md`
  - `kernel/src/lib.rs`, `kernel/src/inflate.rs`, `kernel/src/inflate/tests.rs`
  - `test/cases/l16a1-s1/**` (unchanged evidence from the design branch)
  - `test/parity/l16a1-s1.test.mjs`
- **Forbidden Paths**
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `docker-compose*.yml`, `Dockerfile*`, `host/**`, `kernel/src/cmd/**`
- **Conditional Paths**
  - `size-budget.json`, `DIVERGENCES.md`
- **Exception process** — record BRxx-EXn with rationale, impact and rollback first.

## Feedback Loop
No exception. Conductor removes the scope file before merge.

## Plan / Todo
- [x] Confirm origin/main base and immutable cases.
- [x] Implement bounded decoding and error propagation.
- [x] Verify native, parity and unchanged shipped core.

## PR #220 review follow-up
Limit this fix to the decoder and its native tests. Check all bytes following a validated
trailer, bound padding scans by fuel, and keep output staged until the full stream validates.
Leave command registration and the oracle discrepancy after padding for S5 review.

## Original validation

Native tests passed in both configurations (1155 and 1201, one existing ignored sweep each).
The decoder replayed all ten fixtures. All 105 Node tests passed. Both default builds shipped
the same 1676641-byte core, 677287 B gzip-9. The first consumer must measure linkage cost.
