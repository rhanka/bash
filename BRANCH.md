# Feat: L14a S7 — AWK main and file `getline`, file cursor cache and I/O budgets

## Objective
Slice S7 of lot L14a (AWK core): the main-input and file `getline` forms (bare, variable and
field destinations, restricted `< expr` source), one cached cursor per normalized VFS path with
the shared metered reader, the seam against the current main source, `maxInputBytes` accounting
across main and explicit reads, the `maxFileDescriptors` cursor cap, and `getline` coverage
(spec `spec/lots/L14a.md` §5.7, §5.8, §5.9; rows 53b, 55-63, 69b, 71). Review also probes close, pipe input and redirection ordering against the oracle.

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
- **Conditional Paths (declared `BR14a7-EXn` exceptions below)**:
  - `kernel/src/cmd/mod.rs`, `kernel/src/fiber/vm.rs` and `kernel/src/fiber.rs` under BR14a-EX1.
  - `DIVERGENCES.md`, `test/parity/exclusions.json` only for documented oracle differences.

## Feedback Loop
- **BR14a-EX1**. The requested pipe probe requires nested script capture, originally planned for S8.
  Reuse the existing child scope, metering and pipe buffers for AWK. Existing argv dispatch
  stays unchanged. Revert the pipe parser and capture commits together to roll back.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**: confirm `feat/l14a-s7` from `feat/l14a-s6` (PR #200),
      scope boundaries, base core gzip 678,773 B (`dist/js/kernel/kernel.core.wasm`), R4 3,593.
- [x] **Lot 1 — Oracle cases**: record `53b`, `55-63`, `69b`, `71` by running the adapter;
      `test/parity/l14a-s7.test.mjs` modelled on `l14a-s6`. Strict cases pass; `63`/`63b`
      excluded as S-L14a-1/3/4 with direct pins.
- [x] **Lot 2 — Parser**: `getline` keyword and forms (bare/var, `< expr` source), array
      destination rejection, `getline` coverage kind. Oracle pins: `$field` after `getline`
      is a concatenation operand, not a destination (case 58).
- [x] **Lot 3 — Cursors and budgets**: main cursor in `State`, per-path file cursor cache,
      `maxInputBytes` debit for explicit reads, `maxFileDescriptors` cursor cap, suspend/resume
      of a first file open through the frame with writes drained first.
- [x] **Lot 4 — Final validation**: `node tools/build.mjs`, kernel tests with and without
      `test-commands`, parity and direct suites, size report, `tmp/lane.bundle`, `tmp/REPORT.md`.
      Core gzip 682,416 B (+3,643 B over the merged S6 tip; stop line +1,450 B exceeded and
      reported), R4 delta 0, R10 269 against a base of 267 (ceiling 266 already exceeded by
      the base) — see `tmp/REPORT.md`.

## Review of PR #216
- [x] Merge the reviewed S6 changes and main, keeping the main budget.
- [ ] Recheck cursor semantics against recorded programs and fix discrepancies.
- [ ] Validate the kernel, parity, execution and size rules.
