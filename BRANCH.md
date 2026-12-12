# feat: L6b-1 slice S1 — `test` and `[` parity

## Objective
Implement slice S1 of lot L6b-1 (`spec/lots/L6b-1.md` sections 1, 3, 4.6, 5.1, 6.1, 7, 8, 9):
the exact `test`/`[` grammar, integer operands, file predicates, and `-v`/`-o`/`-R`/`-t`
semantics against `just-bash@3.6.0`, with Room-1 oracle cases 1-10 recorded by the
conductor-delegated prerequisite before code.

## Scope / Guardrails
- Scope limited to the S1 allowed paths below; kernel-only, frozen WIT, zero host JS bytes.
- Make-only workflow; branch work in worktree `tmp/l6b1-s1-test`.
- Commits via the lane clone (`tmp/lane-clone`), author/committer
  `Fabien Antoine <fabien.antoine@m4x.org>`, each commit <= 150 changed lines, no AI attribution.
- Zero Python. All new text in English.
- Clean room: no reading of `tmp/refs` or `tmp/bench-engines/just-bash` sources; behaviour
  comes from the spec, committed cases, and black-box oracle runs.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/test_builtin.rs`
  - `kernel/src/fiber/predicate.rs`
  - `kernel/src/fiber/file_pred.rs` (the `valid_path` empty-operand change of spec 5.1.2 only)
  - `kernel/src/fiber/cond_ops.rs` (only if the shared `-v` helper needs the `@`/`#` fix of spec 5.1.2; keeps every `l5` case green)
  - `kernel/src/fiber/pred_tests.rs`
  - `kernel/src/fiber/test_tests.rs` (new)
  - `kernel/src/fiber/vm.rs` (dispatch arms and `mod` declarations only, incl. the `[` missing-`]` string in `try_shell_builtin`)
  - `test/parity/l6b1-s1.test.mjs` (new)
  - `test/l6b1-s1-caps.test.mjs` (new)
  - `BRANCH.md` (this file)
  - Room-1 prerequisite delegated by the lane brief, in its own commits before code:
    `test/cases/l6b1/*.case.json`, `test/cases/l6b1/*.snap.json` (recorded, never hand-crafted),
    `test/parity/exclusions.json` (pending entries only: `pending-fs-fixture` for the case-6
    symlink steps, `pending-l6a` for case 10 while L6a has not landed; S1 has no section-9
    divergence rows, so `DIVERGENCES.md` gains no row from this slice)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/src/cmd/**`, `kernel/src/fiber/syntax/**`, `kernel/src/mem/**`, `kernel/src/fs.rs`,
    `kernel/src/shell.rs`, `kernel/src/glue/**`, `host/**`, `wit/**`, `tools/**`, `harness/**`,
    `kernel/src/limits.rs`, `kernel/build.rs`, `kernel/src/cmd/mod.rs`, `size-budget.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md` (read-only for S1 per spec 3.1; no S1 row exists in spec section 9)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.
  - No exception is planned for S1.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- `BR06b1-EX1` ([approved by the conductor on PR #130](https://github.com/rhanka/bash/pull/130#issuecomment-7641410620)):
  update stale expectations in
  `kernel/src/fiber/tests.rs` (2 assertions and 1 comment) and `kernel/src/fiber/cond_tests.rs`
  (1 assertion) that encode pre-S1 `test`/`[` behaviour. Reason: the deliberate spec 5.1 behaviour
  changes (empty path stats the cwd for `test`/`[`, invalid integer operands exit 2, unknown
  2-argument unary is false, shared file-probe empty operands, the 4-argument `! x -o y` shape
  negating its whole compound) invalidate them, and spec 7.6 requires `cargo test --lib` green.
  Impact: test expectations and one comment only, no production code. Rollback: revert the three
  expectation lines and the comment.

## Plan / Todo (lot-based)
- [x] **PR #130 round 5 registry investigation**
  - [x] Confirm `origin/main` is merged and the PR merge tree matches the branch tree.
  - [x] Confirm a clean build generates 328 unique coverage features. The registry inputs
    match `origin/main`, which already registers `test` and `[`.
- [ ] **PR #130 review round 3 follow-up**
  - [ ] Record strict oracle cases for operator-shaped binary operands.
  - [ ] Charge work before scanning `test` and `[` operands and cover the work limit directly.
  - [ ] Run native tests with and without `test-commands`, scoped Node tests, and the size gate.
  - [ ] Publish the lane bundle and `tmp/REPORT-fix-r3.md`. Full `make check` runs in CI.
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm worktree `tmp/l6b1-s1-test` and this `BRANCH.md`.
  - [ ] Measure baseline core gzip (`gzip -9c dist/js/kernel/kernel.core.wasm | wc -c`) and R4 panic-site count.
- [ ] **Lot 1 — Room 1 prerequisite (before code)**
  - [ ] Record spec section 6 cases 1-10 against `just-bash@3.6.0` with the black-box oracle adapter.
  - [ ] Register pending entries (`pending-fs-fixture`, `pending-l6a`) in `test/parity/exclusions.json`.
- [ ] **Lot 2 — Kernel implementation (spec 5.1)**
  - [ ] Grammar rewrite of `TestFrame`, integer grammar, `-c`/`-O`/`-G`/`-N`, `-v`/`-o` wiring, `-R`/`-t`, empty-path stat, `-nt`/`-ot`/`-ef` empty operands, `[` missing-`]` string.
  - [ ] Native unit tests in `test_tests.rs` (>= 20) and `pred_tests.rs` as needed.
- [ ] **Lot 3 — Parity and caps tests**
  - [ ] `test/parity/l6b1-s1.test.mjs` replays cases 1-10 (case 6 symlink steps and case 10 per pending state).
  - [ ] `test/l6b1-s1-caps.test.mjs` direct assertions.
- [ ] **Lot N — Final validation**
  - [ ] Narrow tests pass; last state builds (`node tools/build.mjs`).
  - [ ] Size gate after merging `origin/main`; every rule passes under existing caps except the no-growth-over-base rule (no signed raise yet), with the measured core gzip delta reported.
  - [ ] `tmp/REPORT.md` written; bundle `<worktree>/tmp/lane.bundle` produced from the lane clone.
