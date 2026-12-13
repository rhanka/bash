# Fix: L13 slice S2 review round 1 — `sed` EOF limit, work accounting, expansion order, zero-bound range

## Objective
Address every blocking finding of the S2 review (`review-160-r1-gpt`) on PR #160: route the `N` end-of-input
print through the sed limit diagnostic, charge the S2 work the spec requires, check expansion limits before
growing a buffer, and close the `[0, 0]` step interval on line 1.

## Scope / Guardrails
- Scope limited to the S2 fix paths below; `spec/lots/L13.md` §4.3.1, §5.3, §5.4, §5.7 are the authority.
- Fix forward on `feat/l13-s2`; no behaviour change outside the four findings.
- Commits via the lane clone; no AI/agent attribution; <= 150 hand-written lines per commit.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/sed.rs` (frame, limits, tests)
  - `kernel/src/cmd/sed_core/exec.rs` (cycle executor)
  - `kernel/src/cmd/sed_core/parse.rs` (parser work accounting)
  - `test/cases/l13/s2-18-zero-step-range.*.json`, `s2-19-append-eof-limit.*.json`,
    `s2-20-list-expand-limit.*.json` (new oracle cases and their recorded snapshots)
  - `test/l13-s2.test.mjs` (the findings the oracle cannot express: work accounting and the
    pre-growth checks)
- **Forbidden Paths (must not change in this branch)**:
  - `size-budget.json`, `tools/**`, `harness/**`, `test/parity/exclusions.json`
  - `kernel/src/cmd/support/**`, `kernel/src/regex/**`, `kernel/src/fiber/**`, `host/**`, `wit/**`
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
- **Conditional Paths (allowed only with explicit exception when not in Allowed Paths)**:
  - `DIVERGENCES.md`, `test/cases/l13/**` (case files other than the three added here)
- **Exception process**: declare `BR160-EXn` in `## Feedback Loop` before touching a conditional path.

## Feedback Loop
- `BR160-EX1` — `DIVERGENCES.md`, merge conflict only. `origin/main` took V60-V63 for the L6a `unset` rows,
  so the resolution keeps them and renumbers this branch's L13 rows V60-V66 to V64-V70 with the usual
  "(renumbered from Vxx on the origin/main merge)" note. Documentation only, no behaviour change.
  Rollback: revert the merge commit.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline, merge and measure**
  - [x] Merge `origin/main` (`b2ef553b`) into `feat/l13-s2`; resolve the `DIVERGENCES.md` conflict (`BR160-EX1`).
  - [x] Baseline core: `1,336,053` B raw, `535,402` B `gzip -9c`.
- [x] **Lot 1 — P1: `N` at the end of input and the S2 work charges**
  - [x] `exec::finish_append` limits go through `limit_poll` like `append_line`.
  - [x] Charge the `h`/`g` copies, the `y` set scans, and each label comparison of the parser.
- [x] **Lot 2 — P2: pre-growth expansion checks and the zero-bound range**
  - [x] `emit_list` and `transliterate` refuse the growth before extending their buffer.
  - [x] `first~step,0` selects line 1 and closes there.
- [x] **Lot 3 — Oracle cases and direct tests**
  - [x] Record `l13/s2-18..20` against the reference adapter; replay them in `test/parity/l13-s2.test.mjs`.
  - [x] Direct tests in `kernel/src/cmd/sed.rs` for every finding, including the pre-growth ordering,
    which an oracle case cannot express (the harness reads the fs back, so `maxStringLength` must stay
    above the built-in path lengths: the cases use 64, the unit test lowers `maxLiveBytes` instead).
- [x] **Lot 4 — Final validation**
  - [x] `cargo test -p sentropic-bash-kernel --lib cmd::cmd_sed`: 14 tests green (0.10 s).
  - [x] `node --test test/parity/l13-s2.test.mjs`: 26 ok, 0 failed (the three new cases replay).
    `node --test test/l13-s2.test.mjs`: 7 ok.
  - [x] Size gate from the base judges (`tmp/size-base`): every cap green, `exec::run` `5739`/`6000` B,
    R4 `3516`/`3599`, R6 `21`/`21`, R10 `266`/`266`. The `no growth` rule against the base CI build
    still fails on the whole branch (`core` `537864` vs `532446` B gz, i.e. `+5418`): that growth is the
    S1/S2 feature growth merged before this round (`535402` B gz before the `origin/main` merge, `537720`
    B gz before this round's fixes), so it needs a raise in `size-budget.json`, which this round's scope
    forbids.

## Measurements
- Core (`dist/js/kernel/kernel.core.wasm`): `1,344,362` B raw, `538,253` B `gzip -9c`; the post-merge
  baseline was `538,097` B, so the four fixes cost `+156` B.
- Named core (gate build): `537,864` B gz, `exec::run` `5739` B of `6000` (was `5565`, so `+174`).
- Rule counts after the round: R4 `3516`/`3599` (`+5` panic sites), R6 `21`/`21`, R10 `266`/`266`,
  r1 `42`/`49`, r3 `41`/`61`, r5 `0`/`6`.
