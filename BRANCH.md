# feat: L9b S4b — tee follow-up slice

## Objective
Build the `tee` follow-up slice split out of S4 (`feat/l9b-s4-cat-tee`, PR #106):
the `tee` command of spec/lots/L9b.md section 5.19 (flag `-a`/`--append`,
`--help`, coverage id `cmd:flag:tee:-a`), its first-consumer shared module
`support/fs_err` (section 4.2), and its oracle cases 01/02 (tee steps),
09-13 and 16 against just-bash. Baseline gzip 401871 bytes, R4 panic sites
3467, on the cat-only parent head.

## Scope / Guardrails
- Scope limited to slice S4b of spec/lots/L9b.md section 3 (S4 row) plus the
  global allowed paths of that section; `cat` is unchanged.
- Branch `feat/l9b-s4b-tee` in worktree `tmp/l9b-s4b`, stacked on
  `feat/l9b-s4-cat-tee`.
- Commits via a local clone and bundle for the conductor; no AI attribution.
- Zero Python. All new text in English.
- Behaviour evidence: section 5.19 of the spec and black-box oracle
  recordings (`tools/parity-record.mjs` against the just-bash adapter);
  no reference source is read.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only the `COVERAGE_FEATURES.len()` literal and
    the `COVERAGE_BY_NAME` table regeneration for 233 features)
  - `kernel/src/cmd/tee.rs`
  - `kernel/src/cmd/support/fs_err.rs` (only under the identical-file rule of
    spec section 2.4 item 3)
  - `kernel/src/cmd/support/mod.rs` (only the `fs_err` module line)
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
  - `DIVERGENCES.md` (the conductor registers the V row for `P-L9b-9`; this
    branch keys its Group D cases locally in the parity test file)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- `test/parity/exclusions.json` is conductor-owned
  (errata E2) and untouched here; the `P-L9b-9` Group D cases are keyed in
  the parity test file locally.
- `BR-s4b-EX1` (declared before touching the path): `kernel/src/cmd/cat.rs`
  is touched by one behaviour-identical refactor of the read match in
  `Cat::resume` (consume `io::Read` in the match arms instead of borrowing
  it), solely to drop the `drop_in_place<io::Read>` instantiation so the
  size gate R10 ceiling holds with the new `Tee` frame type (see
  `tmp/REPORT.md`). Reason: the merged base already sits at the R10 ceiling
  (266) and any new frame type adds one; no budget edit is allowed.
  Impact: none on behaviour (same bytes, same diagnostics, same statuses;
  the S4 cat cases pin it). Rollback: revert that single commit.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b-s4b` on `feat/l9b-s4b-tee` (base `feat/l9b-s4-cat-tee`).
  - [x] Baseline gzip 401871 bytes, R4 panic sites 3467.
- [ ] **Lot 1 — Command**
  - [ ] `support/fs_err` (identical-file rule) and `tee` registration (233 coverage features).
  - [ ] `tee` streaming, write-failure diagnostics, `-` as second stdout (P-L9b-9).
  - [ ] Lot gate: `node tools/build.mjs`, narrow cargo and node tests.
- [ ] **Lot 2 — Oracle cases**
  - [ ] Cases 09-13, 16 and the tee steps of 01/02 recorded against just-bash.
  - [ ] Parity replay green; Group D cases keyed locally under `P-L9b-9`.
- [ ] **Lot N — Final validation**
  - [ ] Merge `origin/main`; size gate green except the no-growth-over-base
    rule (no signed raise yet; delta reported).
  - [ ] Bundle the branch for the conductor; write `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
