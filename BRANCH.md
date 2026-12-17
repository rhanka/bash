# Feat: register md5sum, sha1sum and sha256sum (lot L9c-hash)

## Objective
Register the three checksum commands `md5sum`, `sha1sum` and `sha256sum` on top of the existing
`kernel::hash` digests (lot L8b), reproducing the just-bash 3.6.0 behaviour recorded from the oracle.

## Scope / Guardrails
- Scope limited to registering three leaf commands and their parity proof.
- No new hash code: `kernel/src/hash.rs` is read-only for this branch.
- Commits atomic, <= 150 changed lines each, English, no AI/agent attribution.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `spec/lots/L9c-hash.md`
  - `kernel/src/cmd/hashsum.rs` (new: the three `CommandSpec` entries)
  - `kernel/src/cmd/mod.rs` (generated-registry test count only)
  - `kernel/src/cmd/support/inputs.rs` (failure and stdin accessors)
  - `kernel/src/cmd/support/mod.rs` (wire the new test module)
  - `kernel/src/cmd/support/{hashsum_*,tests_hashsum*}.rs`
  - `kernel/src/num/mod.rs` (BR221-EX1, whitespace predicate visibility only)
  - `test/cases/l9c-hash/**` (new: cases and their recorded snapshots)
  - `test/parity/l9c-hash.test.mjs` (new)
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs`, `test/l9b-s1-direct.test.mjs`, `test/l9b-s2-direct.test.mjs`
    (registry name lists and coverage counts only)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `kernel/src/hash.rs`
  - `test/parity/exclusions.json`
  - `dist/**`, `host/**`, `packages/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md` (only if a case cannot be reproduced and its exclusion row is justified)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` under `## Feedback Loop` before touching a conditional path.

## Feedback Loop
- BR221-EX1 exposes the existing JS whitespace predicate within the crate for checksum lists.
  This avoids duplicating a Unicode table. Roll back the visibility change with its caller.
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] Lot 0 — Probe the three commands with the oracle and review shared L9b helpers.
- [x] Lot 1 — Document options, diagnostics and both modes in `spec/lots/L9c-hash.md`.
- [x] Lot 2 — Register the commands, implement both modes and update registry tests.
- [x] Lot 3 — Run native tests and replay the recorded cases through the parity suite.
- [x] Lot 4 — Build the kernel and record validation and size measurements.
- [x] R2-B1 — Handle one leading BOM per check input and verify that data bytes stay intact.
