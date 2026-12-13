# Feat: L13 slice S3 — `sed` in-place editing, file commands and the size gate

## Objective
Land slice S3 of lot L13 (`spec/lots/L13.md` §2.2, §5.5, §5.6, §5.7, §6.3 and every section they cite):
`-i[SUFFIX]`, the file commands `r R w W` and `s///w`, `F v e`, their unit tests, the recorded S3 oracle
cases and the M4 size gate on top of slice S2.

## Scope / Guardrails
- Scope limited to the three `sed_core` modules, the `sed` frame and the S3 tests.
- Make-only workflow; branch work in worktree `tmp/l13-s3`.
- Commits via the branch rules; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Clean room: no reference source read; the S3 snapshots come from black-box runs of the parity adapter.
- Size: no re-implementation of line splitting, input acquisition, diagnostics, path normalization or
  the VFS; §5.5/§5.6 reuse `support::fs_err`, `VfsAccess` and `ctx.vfs().resolve`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/sed.rs` (frame: `-i` phases, file-slot table, commit and finalization)
  - `kernel/src/cmd/sed_core/mod.rs` (program types: `Sub.write`, the file `Op` arms, `Program.files`)
  - `kernel/src/cmd/sed_core/parse.rs` (parser arms: `r R w W`, `F v e`, `s///w`)
  - `kernel/src/cmd/sed_core/exec.rs` (executor arms, read cache and cursor, write buffers)
  - `test/cases/l13/s3-*.case.json` and `test/cases/l13/s3-*.snap.json` (recorded, never edited)
  - `test/parity/l13-s3.test.mjs`
  - `test/l13-s3.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `LICENSE`
  - `.githooks/**`
  - `.github/workflows/**`
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `harness/**`, `host/**`, `kernel/src/fiber/**`
  - `kernel/src/cmd/mod.rs`, `kernel/src/cmd/support/**`, `kernel/src/regex/**`
  - `test/parity/exclusions.json`
  - the S1 and S2 case files, their parity tests and their direct tests
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md`, only for the eleven rows of `## Feedback Loop` below.
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- `BR13-EX5` — `DIVERGENCES.md`, one table row per S3 divergence (reason: the spec registers accepted rows
  there, and the S3 parity snapshots record the reference for them; §8.1 rows `P-L13-9`, `P-L13-11`,
  `P-L13-12`, `P-L13-14`, `P-L13-15`, `P-L13-16`, `P-L13-19` and the four rows S3 found while recording
  `P-L13-20`, `P-L13-21`, `P-L13-22`, `P-L13-23`). Impact: eleven added table rows, no other change.
  Rollback: revert with the S3 consumer; `test/parity/l13-s3.test.mjs` declares the same rows locally, so
  neither the base exclusions file nor the S1/S2 replay depends on them.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l13-s3`, branch `feat/l13-s3` stacked on `feat/l13-s2`, scope boundaries
    and `BR13-EX5`.
  - [x] Record the S3 oracle cases with the black-box reference adapter.
- [x] **Lot 1 — Frame and `-i`**
  - [x] `Phase` sequence: scripts, prepare (NUL destinations), auxiliary reads, inputs, `w` truncation,
    run, mutation, finalization, flush.
  - [x] File-slot table (`keys/norms/spells/kinds`) shared by `r R w W` and `s///w`, `/dev/stdout|stderr`
    sinks, per-operand commit with `<F><SUFFIX>` backup, `lstat`, symlink removal and mode preservation.
  - [x] `-i` without an operand, missing operand, directory, `-` and `q`/`Q` rules of §5.6.
- [x] **Lot 2 — Commands**
  - [x] `r R w W` parsing, the read cache shared per name, the `R` cursor, the write buffers per
    destination and first-occurrence final order.
  - [x] `s///w`, `F`, `v` (ignored with or without text) and the `e` sandbox diagnostic.
- [x] **Lot 3 — Tests**
  - [x] Strict parity `test/parity/l13-s3.test.mjs` over the recorded S3 cases.
  - [x] Direct divergence assertions for the S3 rows of §8.1 and the S3 coverage ids.
  - [x] Native unit tests for the `-i` commit and the file commands.
- [ ] **Lot 4 — Size gate and final validation (M4)**
  - [x] Merge `origin/main` (`ba090cfa56`) into the branch in `tmp/lane-clone`.
  - [ ] Pass `make size` under the existing caps: `r6 21/21` holds after the bodies that crossed
    6000 B were split (`exec::run` delegated to four helpers, the `{`/`}` arms moved to
    `Parser::group`), `r10 273/266` does not. The seven over are inherited from the S1 tip: S2 left
    the same `273`, and reaching `266` needs type-level restructuring well past this slice or the
    budget's raise mechanism, which this lane forbids. `size-budget.json` and `tools/size-gate.mjs`
    are untouched; the measured core is `539181 B gz` against a cap of `548311 B`, `9130 B` under.
    Measurement and the exact rows are in `tmp/REPORT.md`.
  - [x] `tmp/REPORT.md` with cases passing, the measured core gzip delta and the open divergences.
