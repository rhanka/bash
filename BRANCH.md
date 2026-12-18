# Feat: L14a S7 — AWK main and file `getline`, file cursor cache and I/O budgets

## Objective
Slice S7 of lot L14a (AWK core): the main-input and file `getline` forms (bare, variable and
field destinations, restricted `< expr` source), one cached cursor per normalized VFS path with
the shared metered reader, the seam against the current main source, `maxInputBytes` accounting
across main and explicit reads, the `maxFileDescriptors` cursor cap, and `getline` coverage
(spec `spec/lots/L14a.md` §5.7, §5.8, §5.9; rows 53b, 55-63, 69b, 71). Review extends the slice to
pipe input, including nested script capture and separate per-command cursors.

## Scope / Guardrails
- Scope limited to slice S7 of `spec/lots/L14a.md` (row S7: main and file `getline`, the file
  cursor cache and the I/O budgets; seam: file cursor vs current source; groups `53b`, `55-63`,
  `69b`, `71`) and the sections it cites (§4.2 resumption and I/O, §5.7-5.9, §9 S-L14a-1/3/4).
- Branch work in worktree `tmp/fix-216` (commits in `tmp/lane-clone`); no AI/agent attribution.
- Zero Python. All new text in English.
- Measure gzip against main and S6. Keep R1 <= 49, R6 <= 21 and R10 <= 266.
- Review commits stay within 150 changed lines outside test cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/awk.rs`
  - `kernel/src/cmd/awk/**`
  - `kernel/src/fiber/tests.rs` for the capture unwind matrix
  - `test/l14a-s7.test.mjs`
  - `test/parity/l14a-s7.test.mjs`
  - `test/cases/l14a-s7/**`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `.track/**`
  - `size-budget.json`
  - `tools/size-gate.mjs`
- **Conditional Paths (declared `BR14a-EXn` exceptions below)**:
  - `kernel/src/cmd/mod.rs`, `kernel/src/fiber/vm.rs` and `kernel/src/fiber.rs` under BR14a-EX1.
  - `kernel/src/fiber/scope.rs` under BR14a-EX2.
  - `test/parity/l14a-s6.test.mjs` only to align the S6 divergence ID on merge.
  - `DIVERGENCES.md`, `test/parity/exclusions.json` only for documented oracle differences.

## Feedback Loop
- **BR14a-EX1**. The requested pipe probe requires nested script capture, originally planned for S8.
  Reuse the existing child scope, metering and pipe buffers for AWK. Existing argv dispatch
  stays unchanged. Revert the pipe parser and capture commits together to roll back.

- **BR14a-EX2**. A timeout can discard an AWK caller while its stdin is parked.
  Release that lease when unwinding the capture, before restoring the enclosing script.
  Keep normal returns resumable. Revert the unwind and restoration changes together to roll back.

## Round 2 — L14a S7
- [ ] Integrate S6 array ownership and redirect accounting, then current main.
- [ ] Verify stdin after timeout and cover abort, work exhaustion and fatal errors
      across nested captures and scripts, including a surviving outer capture.
- [ ] Replay S7 with ordinary and single-unit fuel, check both release kernel suites
      and record size against S7, S6 and main.

## Previous validation
- [x] Merge current S6 and reconcile its call, redirect and range continuations with S7.
- [x] Preserve mounted input across BEGIN captures and test all getline forms in each phase.
- [x] Restore left-to-right concatenation and check its precedence and coverage order.
- [x] Recheck all 29 S7 snapshots against just-bash 3.6.0. Cases 80–87 add 72 steps,
      including a matrix of eight getline forms and six input sources. All 27 applicable
      cases match. Existing exceptions for 63 and 63b retain their direct limit tests.
- [x] Check suspended function calls, both range endpoints, field assignment order,
      nested captures and shared shell input with the S6 evaluator.
- [x] Validate the release build, direct tests and parity. Core gzip is 778,674 bytes,
      down 1,384 from the reviewed S7 tip. It is up 2,865 from S6 (775,809) and 8,559
      from main (770,115). The S7 estimate of +1,450 bytes is exceeded by 1,415 with
      pipe capture included under BR14a-EX1. See `tmp/REPORT-fix.md`.
- [x] Verify both release kernel suites. The default suite passed 1,466 and the
      test-commands suite passed 1,512 with one ignored in each. R1 is 48, R6 is 21,
      R10 is 233 and R4 remains at 3,593.
