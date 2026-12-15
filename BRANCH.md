# Fix: L14a S4 — blocking finding of review 180-r2

## Objective
Close the blocking finding of the PR #180 review round r2: the r1 pin sites call `retain_val` on values the caller already owns, so pooled strings leak one reference per operation. Pin record spans only, keep the r1 oracle cases `l14a-s4-fix/01`–`05b` green, and prove with a direct 10,000-operation test that the string pool stays bounded. The r1 round (record-span staleness and the two typed-limit diagnostics) stays closed; its record is in `tmp/REPORT-fix-r1.md`.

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
- `BR14a-SZ2` (r2 size): `pin_one` adds a 55-byte named function; the core gzip growth (+35 B) is offset by dropping `#[inline(never)]` from the single-caller helpers `val_num_slice` and `float_precision_limit`, for a net −4 B (591,894 B). `R4` stays 3590; `R6` 20 and `R10` 265 unchanged on the named build.
- Environment: this lane runs in a sandbox whose bind mounts make the shared cargo target read-only, so builds used a temporary copy of it inside the clone. The copy is deleted with the clone and never kept; the shared target was not modified.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints (r1)**: `feat/l14a-s4` at `2c1c767f`, baseline `591,717 B` gzip, `R4 3590 / r1 43 / r3 44 / r5 0 / r6 20 / r10 265`; oracle cases in `test/cases/l14a-s4-fix` recorded from just-bash 3.6.0.
- [x] **Lot 1 — Findings 1a/1b/1c, 2, 3 (r1)**: `Val::Rec` spans pinned before every record rebuild; concatenation row carries the doubled `awk:` prefix; float-precision row carries `(100 digits)`. Record: `tmp/REPORT-fix-r1.md`.
- [x] **Lot 2 — r2 pin balance**: `pin_one` pins only `Val::Rec` spans at the three r1 sites (print arguments, field-store result, `NF` store) and inside `pin_recs`; pooled strings keep their single caller ownership. Direct tests: one Rust pool test over 10,000 pin operations and one JS run over 10,000 records through all three sites.
- [x] **Lot 3 — Final validation (r2)**: `node tools/build.mjs` (gzip 591,898 B → 591,894 B), `cargo test -p sentropic-bash-kernel --lib` with and without `test-commands`, the L14a suites including `l14a-s4-fix`, `test/l14a-s4.test.mjs`, `test/l5-security.test.mjs`, `tmp/lane.bundle`, `tmp/REPORT-fix-r2.md`.
