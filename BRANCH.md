# feat: L9b S4 — complete cat, add tee

## Objective
Complete the LA1 `cat` pilot to the full option grammar of spec/lots/L9b.md
section 5.18 (flags `-n -b -s -E -T -v -e -t -A -u`, `--help`, coverage ids)
and add `tee` (section 5.19, `-a`/`--append`), the two streaming commands of
slice S4, with their 16 oracle cases recorded against just-bash.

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
  - `kernel/src/cmd/support/mod.rs` (only the `fs_err` module line)
  - `kernel/src/cmd/cat.rs`, `kernel/src/cmd/tee.rs`
  - `kernel/src/cmd/support/fs_err.rs` (identical-file rule, section 2.4 item 3)
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (registry lists and counts only)
  - `test/parity/exclusions.json` (only the `P-L9b-9` divergence entry)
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
  - `DIVERGENCES.md` (the conductor registers the V row for `P-L9b-9`; this lane only requests it)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception declared. `P-L9b-9` is shipped as a Group D divergence in
  `test/parity/exclusions.json`; the V-number registration in `DIVERGENCES.md`
  is requested from the conductor (section 9.1 of the spec).

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b-s4` on `feat/l9b-s4-cat-tee` (base `spec/l9b`).
  - [x] Baseline gzip 406139 bytes, R4 panic sites 3596.
- [ ] **Lot 1 — Oracle cases**
  - [ ] Write the 16 cases of section 6.4 in `test/cases/l9b-s4/`.
  - [ ] Record snapshots with `tools/parity-record.mjs` (just-bash adapter, black box).
- [ ] **Lot 2 — Commands**
  - [ ] `support/fs_err.rs` (section 4.2 text), `cat` completion, new `tee`.
  - [ ] Registry counts: coverage features 225 + 8 = 233, names + `tee`.
  - [ ] Lot gate: `node tools/build.mjs`, narrow cargo and node tests.
- [ ] **Lot N — Final validation**
  - [ ] Parity replay green (Group A exact, Group D `P-L9b-9` excluded with direct tests).
  - [ ] Bundle the branch for the conductor; write `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
