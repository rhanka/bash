# Fix: L16a-1 A5 gzip size gate

## Objective
Return the named core to at most 266 drop_in_place functions while preserving gzip, gunzip and zcat behaviour.

## Scope / Guardrails
- Work in tmp/plan-a5 on feat/l16a1-s5. Deliver a local bundle only.
- Selective staging, make commit, attribution hook, English text and zero Python.
- Keep the existing codecs, flags, file handling and recorded cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/gzip.rs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `.track/**`, tests, judges and all unlisted paths.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/parts/deflate.rs` and `kernel/src/cmd/parts/lz77.rs` under BR274-EX1.
- **Exception process**:
  - Declare BRxx-EXn with reason, impact and rollback before any exception.

## Feedback Loop
- BR274-EX1. The remaining two R10 functions come from the gzip encoder and its LZ77 window. Consolidate matcher cleanup and reuse existing storage types with identical link widths. No format, compression policy or public API changes. Revert the encoder commit to roll back.
- Report the measured size and rule counts to the conductor.

## Plan / Todo (lot-based)
- [ ] Measure main and the merged A5 baseline.
- [ ] Reduce drop glue in the gzip command.
- [ ] Run both release library suites, build, size gate and targeted Node suites.
- [ ] Remove temporary scope and verify the bundle.
