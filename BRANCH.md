# Fix: L14a S4 — blocking findings of review 180-r1

## Objective
Close every blocking finding of the PR #180 review round r1: record-span staleness in print arguments, in a field store's result and in an `NF` store, plus the two typed-limit diagnostics (doubled `awk:` prefix on the concatenation row, `(100 digits)` on the float-precision row). The size-fit round that preceded this one is closed, so its scope no longer applies here; its record stays in commit `2c1c767f` and `tmp/REPORT-size-fit.md`.

## Scope / Guardrails
- Scope limited to the AWK runtime shipped by S4 and to the oracle cases that pin the fixed behaviours.
- Every fixed behaviour is recorded from just-bash 3.6.0 (black box) before the fix lands.
- Size: gzip of the shipped core reported before and after; `R4 <= 3599`, `R6 <= 21`, `R10 <= 266`; `size-budget.json` is read-only.
- Release builds only, one cargo compilation machine-wide, no private Rust target.
- Commits are atomic and <= 150 changed lines; no AI attribution. Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/awk.rs`
  - `kernel/src/cmd/awk/**`
  - `test/cases/l14a-s4-fix/**`
  - `test/parity/l14a-s4-fix.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
  - the frozen S1-S4 acceptance material: `test/cases/l14a-s1/**`, `test/cases/l14a-s2/**`, `test/cases/l14a-s3/**`, `test/cases/l14a-s4/**`, `test/parity/l14a-s1.test.mjs`, `test/parity/l14a-s2.test.mjs`, `test/parity/l14a-s3.test.mjs`, `test/parity/l14a-s4.test.mjs`, `test/l14a-s4.test.mjs`
  - `kernel/src/fs.rs`, `kernel/src/fiber.rs`, `kernel/src/mem/**`, `kernel/src/glue/**`
- **Conditional Paths (declared `BR14a-SZ1` exceptions below)**:
  - `kernel/src/cmd/mod.rs`
  - `kernel/src/format/printf.rs`
  - `kernel/src/cmd/support/mod.rs`
- **Exception process**: declare `BRxx-EXn` in `## Feedback Loop` before touching a conditional or forbidden path.

## Feedback Loop
- `BR14a-SZ1` not exercised this round: the shared limit formatter, the bash printf engine and the registration table are byte-identical. The `(100 digits)` row is rendered by the AWK caller through the existing `raw_limit` helper, and the two limit rows that halt the shell are excluded from parity with their oracle diagnostics asserted directly in `test/parity/l14a-s4-fix.test.mjs`.
- conductor/owner: `clarification` — the lane brief's trailing line "Push when green (plain git push)" contradicts its own HARD RULES ("no push"). Delivery is the bundle at `tmp/lane.bundle`; no push was made.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**: `feat/l14a-s4` at `2c1c767f`, shared cargo target, baseline `591,717 B` gzip, `R4 3590 / r1 43 / r3 44 / r5 0 / r6 20 / r10 265`.
- [x] **Lot 1 — Oracle first**: 7 cases in `test/cases/l14a-s4-fix`, snapshots recorded from just-bash 3.6.0 through `tools/parity-record.mjs`.
- [x] **Lot 2 — Findings 1a/1b/1c**: `Val::Rec` spans are pinned before every record rebuild (print argument, field-store result, `NF` store stack and result), and the two slice sites stopped indexing `rec0` directly.
- [x] **Lot 3 — Findings 2/3**: concatenation row carries the doubled `awk:` prefix; float-precision row carries `(100 digits)`.
- [x] **Lot 4 — Final validation**: `node tools/build.mjs`, `cargo test -p sentropic-bash-kernel --lib` with and without `test-commands`, the S1-S4 parity suites, `test/l14a-s4.test.mjs`, `test/l5-security.test.mjs`, `tmp/lane.bundle`, `tmp/REPORT-fix-r1.md`.
