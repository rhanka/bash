# feat: L9b S4 — complete cat (tee split to S4b)

## Objective
Complete the LA1 `cat` pilot to the full option grammar of spec/lots/L9b.md
section 5.18 (flags `-n -b -s -E -T -v -e -t -A -u`, `--help`, coverage ids)
with its 10 oracle cases recorded against just-bash. `tee` (section 5.19)
was split out after review: cat+tee measured +4,205 B gzip against the
2,300 B stop line, so tee moves to a follow-up branch `feat/l9b-s4b-tee`
(preserved in `tmp/tee.patch`); this branch ships `cat` alone.

## Scope / Guardrails
- Scope limited to slice S4 of spec/lots/L9b.md section 3 (S4 row) plus the
  global allowed paths of that section.
- Branch `feat/l9b-s4-cat-tee` in worktree `tmp/l9b-s4`, based on `spec/l9b`.
- Commits via a local clone and bundle for the conductor; no AI attribution.
- Zero Python. All new text in English.
- Behaviour evidence: section 5.18/5.19 of the spec and black-box oracle
  recordings (`tools/parity-record.mjs` against the just-bash adapter);
  no reference source is read.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only the `COVERAGE_FEATURES.len()` literal)
  - `kernel/src/cmd/cat.rs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (registry lists and counts only)
  - `test/cases/l9b-s4/**`, `test/parity/l9b-s4.test.mjs`, `test/l9b-s4-*.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`, `kernel/src/limits.rs`,
    `kernel/src/num/**`, `kernel/src/format/**`, `kernel/src/base64.rs`,
    `kernel/src/regex/**`, `kernel/src/glob/**`, `kernel/src/fiber/**`, `kernel/src/fiber.rs`
  - every other file of `kernel/src/cmd/`, `host/**`, `types/**`, `wit/**`,
    `tools/**`, `harness/**`, `DIVERGENCES.md`, `size-budget.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md` (the conductor registers the V row for `P-L9b-9` when tee lands on S4b)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception declared. `test/parity/exclusions.json` is conductor-owned
  (errata E2) and untouched here; the `P-L9b-9` Group D row travels with tee
  to S4b, where its cases are keyed in the parity test file locally.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b-s4` on `feat/l9b-s4-cat-tee` (base `spec/l9b`).
  - [x] Baseline gzip 406139 bytes, R4 panic sites 3596.
- [x] **Lot 1 — Oracle cases**
  - [x] Write the section 6.4 cases in `test/cases/l9b-s4/` (10 cat cases remain here).
  - [x] Record snapshots with `tools/parity-record.mjs` (just-bash adapter, black box).
- [x] **Lot 2 — Commands**
  - [x] `cat` completion (tee and `support/fs_err.rs` split to S4b, see `tmp/tee.patch`).
  - [x] Registry counts: coverage features 225 + 7 = 232 (`cat` flags only).
  - [x] Lot gate: `node tools/build.mjs`, narrow cargo and node tests.
- [ ] **Lot N — Final validation**
  - [x] Parity replay green (10 cat cases, strict replay).
  - [x] Bundle the branch for the conductor; write `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
