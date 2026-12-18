# Feat: L14a S6 — AWK user functions, `printf`, output redirection and `close`

## Objective
Slice S6 of lot L14a (AWK core): user-defined functions with array parameters by reference and
scalars by value, recursion with the `maxCallDepth` diagnostic, `printf`/`sprintf` argument lists
through the shared formatter, output redirection `>`, `>>` and `|` as the spec allows, `close`,
immediate writes through the sandbox VFS, and the `maxFileDescriptors` output-target cap.

## Scope / Guardrails
- Scope limited to slice S6 of `spec/lots/L14a.md` (row S6: groups `04c`, `05d`, `31c`, `42d`,
  `44–50`, `51b`, `52`, `53a`, `54`, `70`) and the sections it cites (§9 limits, group tables).
- Branch work in worktree `tmp/fix-200` (commits in `tmp/lane-clone`).
- Zero Python. All new text in English.
- Report core gzip against the PR base. Leave budget changes to the conductor.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/awk.rs`
  - `kernel/src/cmd/awk/**`
  - `test/l14a-s6.test.mjs`
  - `test/parity/l14a-s6.test.mjs`
  - `test/cases/l14a-s6/**`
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
- **Conditional Paths (declared `BR14a6-EXn` exceptions below)**:
  - `kernel/src/cmd/mod.rs`
  - `kernel/src/limits.rs`
  - `DIVERGENCES.md` and `test/parity/exclusions.json` (BR14a6-EX3)

## Feedback Loop
- `BR14a6-EX3` (`DIVERGENCES.md`, `test/parity/exclusions.json`): record the missing
  post-halt `?` environment entry for case 47d under S-L14a-3. Only this case needs
  a separate replay that checks every field. Remove both rows and the special
  assertion if typed halts ever publish the same environment as the oracle.
- `BR14a6-EX1` (`kernel/src/cmd/mod.rs`): the shared `VfsAccess::write_all` truncating write stops
  passing an explicit offset, so a whole command write follows the redirection path rules and
  refuses to replace a directory (S-L14a-5). Affected callers: `sed`, `tee`, `time`, `uniq`,
  `touch`, `split`, `curl_out`, `curl_body`, `gz_io`, `tar_target` and `y_io` keep their contract; only a directory target now fails with `Is a directory` instead of
  being replaced, which matches GNU behaviour. Rollback: revert the `cmd/mod.rs` hunk.
- `BR14a6-EX2` (`kernel/src/limits.rs`): add the `I_FILE_DESC` index so AWK reads the shared
  `maxFileDescriptors` ceiling. Affected callers: none (new constant). Rollback: revert the hunk.

## Round 2 — PR #200
- Merge origin/main and keep the S6 scope. Record cases 47b and 47c in the existing S6 suite.
- Propagate loop control through calls and check pending signals at statement boundaries.
- Bound recursive evaluation before the Wasm stack runs out. Verify typed failure and reuse.
- Compare named core rules and gzip with origin/main. Leave size decisions to the conductor.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**: confirm `feat/l14a-s6` from `feat/l14a-s5`, scope
      boundaries, base core gzip 638,499 B (`dist/js/kernel/kernel.core.wasm`).
- [x] **Lot 1 — Oracle cases**: record `04c`, `05d`, `31c`, `42d`, `44–50`, `51a`, `52`, `53a`,
      `54`, `70` by running the adapter; `test/parity/l14a-s6.test.mjs` with one exclusion
      (`54`, S-L14a-5).
- [x] **Lot 2 — Parser and evaluator**: `function` definitions, call frames with array aliasing,
      `printf` forms, redirect statements, the write queue and its VFS flush, the descriptor cap.
- [x] **Lot 3 — Limits and safety**: `maxCallDepth` at user-function depth, `printf`
      width/precision caps, empty/NUL/root/directory targets rejected with the tree preserved,
      long-loop reference balance.
- [x] **Lot 4 — Final validation**: `node tools/build.mjs`, kernel tests with and without
      `test-commands`, parity and direct suites, `node tools/size-gate.mjs --base-root tmp/base`,
      `tmp/lane.bundle`, `tmp/REPORT.md`.

## Round 3 — PR #200
- L14a S6 remains limited to the allowed paths above. No changes to Track or size budgets.
- B1. Finish each redirect through the VFS before resuming evaluation. Test preservation
  across output, descriptor, work and runtime limits, deadlines and host cancellation.
- B2. Move user calls onto the resumable evaluator stack. Exercise every loop form,
  call sites in all phases and fuel-sliced execution with nested side effects.
- Measure the shipped core against both the reviewed head and origin/main. Report
  remaining divergences and any budget decision to the conductor.

## Round 4 — PR #200
- Keep the L14a S6 path boundaries above. Limit implementation changes to the AWK evaluator.
- B1. Bound cleanup by the local arrays' entries. Check work with a large unrelated
  array, nested aliases, deletion, reused slots and suspended calls.
- B2. Separate redirected print records from stdout accounting. Check both file modes,
  default records, field lists, separators and the existing formatter limits.
- Verify release tests in both feature configurations, the full build, S6 regressions,
  parity and size rules against origin/main. Report outstanding differences.

## PR #200 — parity integration after #309
- Merge origin/main into L14a S6. Keep the allowed and forbidden paths above.
- BR14a6-EX3 also covers reconciling the two V106 entries. Preserve the bzip2 ID
  from main and use V107 for the existing AWK 47d exclusion and its test label.
  Revert this renumbering only if V106 becomes available again.
- Verify both release feature sets, the parity suite, AWK tests and core size.
  Leave command behavior, snapshots, Track and size budgets unchanged by the fix.
