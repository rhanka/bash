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
  - `kernel/src/cmd/support/inputs.rs` (one read-only accessor on the failure list)
  - `kernel/src/cmd/support/mod.rs` (wire the new test module)
  - `kernel/src/cmd/support/tests_hashsum.rs` (new: native tests)
  - `test/cases/l9c-hash/**` (new: cases and their recorded snapshots)
  - `test/parity/l9c-hash.test.mjs` (new)
  - `test/l2.test.mjs`, `test/l9b-s1-direct.test.mjs`, `test/l9b-s2-direct.test.mjs`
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
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Black-box probe of the oracle adapter for the three commands.
  - [x] Read the L9b leaf-command conventions and the existing support helpers.
- [ ] **Lot 1 — Spec from observed behaviour**
  - [ ] `spec/lots/L9c-hash.md`: options, output format, diagnostics, check mode.
- [ ] **Lot 2 — Command implementation**
  - [ ] `kernel/src/cmd/hashsum.rs` with three `CommandSpec` entries.
  - [ ] Data mode, check mode, `--help`, diagnostics and statuses.
- [ ] **Lot 3 — Proof**
  - [ ] `test/cases/l9c-hash/` cases with snapshots recorded by the oracle adapter.
  - [ ] `test/parity/l9c-hash.test.mjs` + native tests.
  - [ ] Registry counts and name lists updated.
- [ ] **Lot 4 — Final validation**
  - [ ] `cargo test -p sentropic-bash-kernel --lib` with and without `--features test-commands`.
  - [ ] `node tools/build.mjs`, then the narrow node tests named by the brief.
  - [ ] Core gzip delta and R4 delta reported in `tmp/REPORT.md`.
