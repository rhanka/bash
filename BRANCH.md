# Fix: L13 slice S2 review rounds 1 and 2 — `sed` limits and work accounting

## Objective
Address every blocking finding of the two S2 reviews on PR #160. Round 1 (`review-160-r1-gpt`): route the
`N` end-of-input print through the sed limit diagnostic, charge the S2 work the spec requires, check
expansion limits before growing a buffer, and close the `[0, 0]` step interval on line 1. Round 2
(`review-160-r2-hydrogen`): size the head that `P` writes exactly, and charge the bytes that `D` moves.

## Scope / Guardrails
- Scope limited to the S2 fix paths below; `spec/lots/L13.md` §4.3.1, §5.3, §5.4, §5.7 are the authority.
- Fix forward on `feat/l13-s2`; no behaviour change outside the reviewed findings.
- Commits via the lane clone; no AI/agent attribution; <= 150 hand-written lines per commit.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/sed.rs` (frame, limits, tests)
  - `kernel/src/cmd/sed_core/exec.rs` (cycle executor)
  - `kernel/src/cmd/sed_core/parse.rs` (parser work accounting)
  - `test/cases/l13/s2-18-zero-step-range.*.json`, `s2-19-append-eof-limit.*.json`,
    `s2-20-list-expand-limit.*.json`, `s2-21-p-first-limit.*.json` (new oracle cases and snapshots)
  - `test/l13-s2.test.mjs` (the findings the oracle cannot express: work accounting and the
    pre-growth checks)
- **Forbidden Paths (must not change in this branch)**:
  - `size-budget.json`, `tools/**`, `harness/**`, `test/parity/exclusions.json`
  - `kernel/src/cmd/support/**`, `kernel/src/regex/**`, `kernel/src/fiber/**`, `host/**`, `wit/**`
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
- **Conditional Paths (allowed only with explicit exception when not in Allowed Paths)**:
  - `DIVERGENCES.md`, `test/cases/l13/**` (case files other than the four added here)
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
- [x] **Lot 3 — Oracle cases and direct tests (round 1)**
  - [x] Record `l13/s2-18..20` against the reference adapter; replay them in `test/parity/l13-s2.test.mjs`.
  - [x] Direct tests in `kernel/src/cmd/sed.rs` for every finding, including the pre-growth ordering,
    which an oracle case cannot express (the harness reads the fs back, so `maxStringLength` must stay
    above the built-in path lengths: the cases use 64, the unit test lowers `maxLiveBytes` instead).
- [x] **Lot 4 — Final validation (round 1)**
  - [x] `cargo test -p sentropic-bash-kernel --lib cmd::cmd_sed`: 14 tests green (0.10 s).
  - [x] `node --test test/parity/l13-s2.test.mjs`: 26 ok, 0 failed (the three new cases replay).
    `node --test test/l13-s2.test.mjs`: 7 ok.
  - [x] Size gate from the base judges (`tmp/size-base`): every cap green, `exec::run` `5739`/`6000` B,
    R4 `3516`/`3599`, R6 `21`/`21`, R10 `266`/`266`. The `no growth` rule against the base CI build
    still fails on the whole branch (`core` `537864` vs `532446` B gz, i.e. `+5418`): that growth is the
    S1/S2 feature growth merged before this round, so it needs a raise in `size-budget.json`, which this
    round's scope forbids.
- [x] **Lot 5 — Round 2: `P` head size and the `D` copy charge**
  - [x] `emit_first` adds the `at + 1` head bytes, not `at + 2` (§5.7): an emit that fills
    `maxStringLength` exactly is allowed.
  - [x] `Op::DeleteFirst` charges the `len - at - 1` bytes its `copy_within` moves before the shift
    (§4.3.1, `S-L13-3` restart).
  - [x] Oracle case `l13/s2-21-p-first-limit` (recorded: `0`, 64 bytes of stdout) and the direct tests
    `first_print_fits_the_output_limit_exactly`, `delete_first_charges_the_copy`.
  - [x] `cargo test -p sentropic-bash-kernel --lib cmd::cmd_sed`: 16 tests green (0.07 s);
    `node --test test/parity/l13-s2.test.mjs`: 27 subtests, 19 passed, 8 skipped, 0 failed;
    `node --test test/l13-s2.test.mjs`: 7 ok.

## Measurements
- Core (`dist/js/kernel/kernel.core.wasm`): `1,344,448` B raw, `538,365` B `gzip -9c`; before this round
  `1,344,362` B raw and `538,253` B gz, so the two round-2 fixes cost `+86` B raw and `+112` B gz.
- Merge of `origin/main` (`177241438`, the `proto/bc` spike) into this branch: clean, no conflict, so
  `BR160-EX1` was not needed this round.
- Size gate run from the base judges at `origin/main`, as CI does: every cap green — core
  `537,878`/`570,839` B gz, eager `22,460`/`23,501`, lazy `9,510`/`9,530`, js-graph `31,970`/`33,031`,
  p-total `649,348`/`683,370`, p-cold `560,338`/`594,340`; rules r1 `42`/`49`, r3 `41`/`61`, r5 `0`/`6`,
  R4 `3,519`/`3,599` (+3 assert sites, the two new tests), R6 `21`/`21`, R10 `266`/`266`.
- Named core `exec::run`: `5,834` B against the `6,000` B R6 threshold (round 1: `5,739`), so the `D`
  charge costs `+95` B in the largest `sed` function and its headroom is now `166` B.
- Open: the §8.2 no-growth rule against the base CI build still fails on the whole branch (`core`
  `537,878` against `532,446` B gz, `+5,432`; `p-total` `649,348` against `643,916`; `p-cold` `560,338`
  against `554,906`). All three failures are that one delta, the S1+S2 feature growth merged before this
  round; it needs a raise in `size-budget.json`, which this lane's scope forbids.
