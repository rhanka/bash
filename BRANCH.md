# Feat: L13 slice S2 — `sed` cycle commands, append queue and iteration accounting

## Objective
Land slice S2 of lot L13 (`spec/lots/L13.md` §2.2, §6.2 and every section they cite): the cycle
commands `n N D P h H g G x b t T : z a i c y = l` on top of slice S1, with the append queue of §5.4
and the iteration accounting of §5.7, their unit tests and the recorded S2 oracle cases.

## Scope / Guardrails
- Scope limited to the two `sed` modules already on the branch and the S2 tests.
- Make-only workflow; branch work in worktree `tmp/l13-s2`.
- Commits via the branch rules; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Clean room: no reference source read; the S2 snapshots come from black-box runs of the parity adapter.
- Size: no re-implementation of line splitting, input acquisition, diagnostics or regex matching.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/sed.rs` (frame: pending read, append queue, iterations)
  - `kernel/src/cmd/sed_core/mod.rs` (program types: the new `Op` arms)
  - `kernel/src/cmd/sed_core/parse.rs` (parser arms, `a i c` text forms, labels, `y`)
  - `kernel/src/cmd/sed_core/exec.rs` (executor arms, branch, append queue, iterations)
  - `test/cases/l13/s2-*.case.json` and `test/cases/l13/s2-*.snap.json` (recorded, never edited)
  - `test/parity/l13-s2.test.mjs`
  - `test/l13-s2.test.mjs`
  - `DIVERGENCES.md` (only the five `l13/s2-*` rows declared below)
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
  - the S1 case files, `test/parity/l13-s1.test.mjs` and `test/l13-s1.test.mjs` (except `BR13-EX4`)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md`, only for the five rows of `## Feedback Loop` below.
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- `BR13-EX3` — `DIVERGENCES.md`, one table row per S2 divergence (reason: the spec registers accepted rows
  there, and the S2 parity snapshots record the reference for them; §8.1 rows `P-L13-5`, `P-L13-6`,
  `P-L13-7`, `P-L13-8`, `P-L13-18`, `S-L13-3` and the §5.4 insert order the reference buffers). Impact: seven
  added table rows, no other change. Rollback: revert with the S2 consumer; the parity test declares the same
  rows locally, as S1 does.
- `BR13-EX4` — `test/l13-s1.test.mjs` and `test/parity/l13-s1.test.mjs`, one line each (reason: the `a` command
  lands in this slice, so S1's `sed - a.txt` expectation and its `s1-08-stdin` exclusion describe a state that
  no longer exists; the recorded snapshot of that case is now replayed). Impact: one assertion replaced by the
  snapshot's empty output and one exclusion line removed. Rollback: revert with the S2 consumer, which
  reinstates the S1 diag only while `a` is unparsed.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l13-s2`, branch `feat/l13-s2`, scope boundaries and `BR13-EX3`.
  - [x] Record the S2 oracle cases with the black-box reference adapter.
- [x] **Lot 1 — Parser**
  - [x] `n N D P h H g G x z =` and `q Q` siblings; `b t T :` labels and targets.
  - [x] `a i c` text forms and escapes; `y` transliteration sets.
- [x] **Lot 2 — Executor**
  - [x] Append queue, `i c = l` immediate writes, `P` first line, `D` restart.
  - [x] `n N` pending reads, `b t T` branch and `substituted`, iteration accounting.
- [x] **Lot 3 — Frame**
  - [x] Pending continuation across host polls, EOF rules of §5.4, `l` folding.
- [x] **Lot 4 — Tests**
  - [x] Strict parity `test/parity/l13-s2.test.mjs` over the recorded S2 cases.
  - [x] Direct divergence assertions for the `S2` rows of §8.1.
  - [x] Native unit tests for the parser, the queue and the iteration reset.
- [ ] **Lot 5 — Final validation**
  - [x] Merge `origin/main` (`522d43da13` is already an ancestor; the merge is a no-op).
  - [ ] Pass `make size` under the existing caps: `r6 21/21` holds, `r10 273/266` does not.
    The slice's own growth is gone (it was `r6 23`, `r10 274`): the two bodies that crossed 6000 B
    are out of line again and the one dropped type S2 added is gone. The remaining seven
    `drop_in_place` instances are inherited — `5` sed types and `8` other-lane command types arrived
    between the `SZ-0a` commit and the S1 tip, `6` disappeared, and reaching `266` needs type-level
    restructuring well past this slice or the budget's raise mechanism, which this lane forbids.
    Measurement and the exact rows are in `tmp/REPORT.md`; the caps, the gate and the budget are
    untouched.
  - [ ] `tmp/REPORT.md` with cases passing, size delta and open divergences.
