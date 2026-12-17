# Feat: register md5sum, sha1sum and sha256sum (lot L9c-hash)

## Objective
Implement the three checksum commands over the L8b digests and prove parity with just-bash 3.6.0.

## Scope / Guardrails
Only leaf commands and their parity proof. Keep commits atomic, in English and within 150 changed lines.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`, `spec/lots/L9c-hash.md`
  - `kernel/src/cmd/hashsum.rs`, `kernel/src/cmd/mod.rs` (registry count only in mod.rs)
  - `kernel/src/cmd/support/inputs.rs`, `kernel/src/cmd/support/mod.rs`
  - `kernel/src/cmd/support/{hashsum_*,tests_hashsum*}.rs`
  - `kernel/src/num/mod.rs` (BR221-EX1, whitespace predicate visibility only)
  - `test/cases/l9c-hash/**`, `test/parity/l9c-hash.test.mjs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs`, `test/l9b-s1-direct.test.mjs`, `test/l9b-s2-direct.test.mjs`
    (registry name lists and coverage counts only)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `kernel/src/hash.rs`, `test/parity/exclusions.json`, `.track/**`
  - `dist/**`, `host/**`, `packages/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md` only for a justified exclusion. Declare BRxx-EXn under Feedback Loop first.

## Feedback Loop
- BR221-EX1 exposes the existing JS whitespace predicate within the crate for checksum lists.
  This avoids duplicating a Unicode table. Roll back the visibility change with its caller.
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] Lots 0–4 — Probe, specify, register and test both modes. Measure the built kernel.
- [x] R2-B1 — Handle one leading BOM per list and preserve data bytes.
- [x] R3-B1 — Decode malformed file lists and compare file and stdin edge cases with the oracle.
