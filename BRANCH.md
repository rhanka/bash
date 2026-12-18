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
  - `size-budget.json`
  - `tools/size-gate.mjs`
- **Conditional Paths (declared `BR14a-EXn` exceptions below)**:
  - `kernel/src/cmd/mod.rs`, `kernel/src/fiber/vm.rs` and `kernel/src/fiber.rs` under BR14a-EX1.
  - `DIVERGENCES.md`, `test/parity/exclusions.json` only for documented oracle differences.

## Feedback Loop
- **BR14a-EX1**. The requested pipe probe requires nested script capture, originally planned for S8.
  Reuse the existing child scope, metering and pipe buffers for AWK. Existing argv dispatch
  stays unchanged. Revert the pipe parser and capture commits together to roll back.

## Plan / Todo (lot-based)
- [ ] Merge current S6 and reconcile its call, redirect and range continuations with S7.
- [ ] Preserve mounted input across BEGIN captures and test all getline forms in each phase.
- [ ] Restore left-to-right concatenation and check its precedence and coverage order.
- [x] Merge the reviewed S6 changes and main, keeping the main budget. S6 already includes
      main. The baseline core gzip is 776,234 bytes on S6 and 770,115 on main.
- [x] Recheck the original cursor cases and record 73–79 against just-bash 3.6.0.
      Nineteen cases match, including all seven new cases. Existing limits in 63 and 63b
      retain their S-L14a-1/3/4 exceptions and direct tests.
- [x] Preserve argument evaluation, formatted redirects, function bindings and range state
      across pending reads. Share the input and descriptor caps with pipe captures.
- [x] Validate release builds, kernel suites with and without test commands, direct tests,
      parity and size rules. Core gzip is 780,058 bytes, up 3,824 from S6 and 9,943 from
      main. The original S7 estimate of +1,450 bytes is exceeded. R1 is 48, R6 is 21,
      R10 is 233 and R4 is unchanged at 3,593. See `tmp/REPORT-fix.md`.
