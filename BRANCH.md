# Fix: PR #370 round-1 review (r10 drop-glue, filter glob parity, divergences)

## Objective
Fix all blocking findings from round-1 review on PR #370 (`feat/grep-recursive`):
- B1: eliminate the 3 new `drop_in_place` monomorphizations so `rules.r10` stays <= 266.
- B2-B4: match the just-bash 3.6.0 oracle on invalid `--exclude`/`--exclude-dir` globs,
  `--include`/`--exclude` with file operands in non-recursive mode, and invalid filter glob errors.
- Record Notes 1-2 (`V111`, `V112`) in `DIVERGENCES.md`, `test/parity/exclusions.json`, and
  `test/cases/grep-r/05-div-empty-operand.*`.

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/grep.rs`, `kernel/src/cmd/parts/grep_walk.rs`, grep-r parity cases,
  `DIVERGENCES.md`, and `test/parity/exclusions.json`.
- Zero Python. All new text in English. No AI/agent attribution.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/grep.rs`
  - `kernel/src/cmd/parts/grep_walk.rs`
  - `test/cases/grep-r/**`
  - `test/parity/grep-r.test.mjs`
  - `test/parity/exclusions.json`
  - `DIVERGENCES.md`
  - `BRANCH.md` (removed in last commit)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`

## Feedback Loop
- subagent/agent: none
- conductor/owner: round-1 review CHANGES-REQUIRED addressed

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirmed baseline core size (2,212,200 B raw / 899,731 B gzip-9) and scope boundaries.
- [ ] **Lot 1 — Remove new drop glue and fix B2-B4 filter parity**
  - [ ] Inline walk state on `GrepFrame` and replace `Filters` with `grep_walk::accept_file`.
  - [ ] Match just-bash 3.6.0 RE2 glob syntax/error rules across recursive and non-recursive modes.
- [ ] **Lot 2 — Parity snapshots and divergence notes**
  - [ ] Update `03-filters` snapshot and record `05-div-empty-operand` (`V111`); document `V112`.
- [ ] **Lot N — Final validation**
  - [ ] Unit tests, `node tools/build.mjs`, `node tools/size-gate.mjs`, and grep parity tests green.
  - [ ] Remove `BRANCH.md` in the last commit before bundling.
