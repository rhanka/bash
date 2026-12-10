# Feat: L9a-1 slice S3 — `sort`

## Objective
Implement the `sort` kernel command exactly as specified in `spec/lots/L9a-1.md`
(sections 2.2, 5.1, 5.3, 5.6 rule 3 and 5.7), backed by the 41 recorded cases
`test/cases/l9a1/s3-*` (31 strict parity, cases 32-41 Group D divergences).

## Scope / Guardrails
- Scope limited to the paths below. Branch work in worktree `tmp/l9a1-s3`.
- Commits via local lane clone bundle (conductor fetches); no AI/agent attribution.
- Zero Python. All new text in English.
- The slice exceeds 1 200 changed lines even after the spec 2.2 relief valve:
  `-c` and `-o` move to a follow-up PR (review fix round). The remaining total
  still needs a conductor split-or-accept decision at review.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/sort.rs`
  - `kernel/src/cmd/mod.rs` (only the `COVERAGE_FEATURES.len()` literal, +14)
  - `test/parity/l9a1-s3.test.mjs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (command-name list and coverage
    count/tail assertions only, +1 name and +14 flags)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`, `kernel/src/limits.rs`,
    `kernel/src/regex/**`, `kernel/src/num/**`, `kernel/src/fiber/**`, `kernel/src/glob/**`,
    `host/**`, `types/**`, `wit/**`, `tools/**`, `harness/**`, `test/cases/**`,
    `test/parity/exclusions.json`, `DIVERGENCES.md`, `bench/**`, every other
    `kernel/src/cmd/` file
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none for this slice (the `kernel/src/glob/**` exception `BR<n>-EX1` belongs to S2)

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9a1-s3` on `feat/l9a1-s3`, baseline build and gzip size recorded.
  - [x] Confirm scope boundaries; no `BRxx-EXn` exception needed for S3.
- [ ] **Lot 1 — `sort` command**
  - [ ] `kernel/src/cmd/sort.rs`: option grammar, keys, seven comparisons, `-u`, `-c`, `-o`, `-s`, diagnostics, `--help`.
  - [ ] Registry count and command lists (+14 coverage flags).
  - [ ] Parity test `test/parity/l9a1-s3.test.mjs` incl. Group D direct assertions (cases 32-41).
  - [ ] Lot gate: `node tools/build.mjs`, narrow `cargo test` for the module, narrow `node --test` parity files.
- [ ] **Lot N — Final validation**
  - [ ] Size delta (`gzip -9c dist/js/kernel/kernel.core.wasm`) and R4 panic-site delta recorded in `tmp/REPORT.md`.
  - [ ] Bundle handed to the conductor; BRANCH.md removed before merge by the conductor.
