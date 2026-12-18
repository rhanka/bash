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
  - `kernel/src/fiber/fdtab.rs`, `kernel/src/fiber/fd_sched.rs`, `kernel/src/fiber/subst.rs`,
    `kernel/src/fiber/redir.rs`, `kernel/src/fiber/redir_ops.rs`, `kernel/src/fiber/read_builtin.rs` and
    `kernel/src/fiber/fdio.rs` under BR14a-EX3.
  - `test/parity/l14a-s6.test.mjs` only to align the S6 divergence ID on merge.
  - `DIVERGENCES.md`, `test/parity/exclusions.json` only for documented oracle differences.

## Feedback Loop
- **BR14a-EX1**. The requested pipe probe requires nested script capture, originally planned for S8.
  Reuse the existing child scope, metering and pipe buffers for AWK. Existing argv dispatch
  stays unchanged. Revert the pipe parser and capture commits together to roll back.

- **BR14a-EX2**. A timeout can discard an AWK caller while its stdin is parked.
  Release that lease when unwinding the capture, before restoring the enclosing script.
  Keep normal returns resumable. Revert the unwind and restoration changes together to roll back.

- **BR14a-EX3**. A command descriptor must advance when AWK opens stdin, while inherited
  group and script inputs retain their offsets. Preserve the distinction through redirection
  setup, forwarding and restoration. A timeout reads an explicit descriptor once and lends
  the buffered contents to the timed command. Preserve the group cursor when a command
  reads directly through the same descriptor. Shell read advances both offsets.
  Revert the descriptor and AWK changes together to roll back.
- **BR14a-EX5**. Extend EX3 to the stage and substitution save points in `kernel/src/fiber/vm.rs`
  and `kernel/src/fiber/subst.rs`. A pipeline or command substitution shares the surrounding
  group cursor. A parenthesized subshell starts with a copy. A duplicate of fd 0 keeps the
  current input, while a fresh command redirect from fd 3 reads the descriptor directly.
  Revert the cursor changes together to restore the previous scope behavior.

## Plan / Todo (lot-based)
- [ ] Replay the group, loop and function regressions and cross four readers with eight contexts.
- [ ] Measure the core against the merged S6 base on main and verify the complete Node suite.
- [x] Merge current S6 and main. Preserve the S7 scope and one S6 recursion exclusion.
- [x] Return borrowed input on every suspension and exit. Consume explicit descriptor reads.
- [x] Replay timeout, abort, error, normal completion and single-unit fuel cases.
- [x] Check the full parity suite, both release kernel configurations, build and size.

## Validation

- All 33 S7 snapshots were confirmed. The 31 replay cases passed at default fuel and
  fuel 1, including the 48 new steps. Cases 63 and 63b retain their direct limit tests.
- The complete parity suite passed 2,221 tests with 278 existing skips. All 39 direct L14a
  tests passed. Both release kernel suites passed (1,526 and 1,572, one ignored each).
- The final core measured 891,108 bytes with gzip -9, up 3,327 over S6 and 9,048 over main.
  The size judge measured 890,462 bytes. R1 was 49, R6 was 20, R10 was 264 and R4 stayed at 3,593.
- Two exploratory mixed redirects differ when persistent fd 0 competes with a file or
  pipeline feeding a group. The kernel selects the group input and the oracle selects
  persistent fd 0 for AWK. The S7 exclusions are unchanged.
