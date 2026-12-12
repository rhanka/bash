# Feat: L6b-1 slice S2 — `let` and `getopts` builtins

## Objective
Implement slice S2 of lot L6b-1 (`spec/lots/L6b-1.md` sections 5.2 and 5.3):
wire `let` to the existing arithmetic evaluator and add a stateless-over-env
`getopts`, with Room-1 oracle cases 11-23 and Group D cases 49-51
(`P-L6b1-1`, `P-L6b1-2`, `P-L6b1-3` registered as V48, V49, V50).

## Scope / Guardrails
- Scope limited to slice S2 paths below; worktree `tmp/l6b1-s2-let`, branch
  `feat/l6b1-s2-let`.
- Commits in a local clone (worktree index is read-only), each <= 150 changed
  lines, author/committer Fabien Antoine, no AI attribution.
- Zero Python. All new text in English.
- Baseline core Wasm before this slice: 987484 raw bytes, 399401 gzip -9 bytes.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/let_builtin.rs`
  - `kernel/src/fiber/getopts.rs`
  - `kernel/src/fiber/let_tests.rs`
  - `kernel/src/fiber/getopts_tests.rs`
  - `kernel/src/fiber/vm.rs` (dispatch arms and test `mod` declarations only)
  - `kernel/src/fiber.rs` (one `mod` line per new module)
  - `kernel/src/fiber/scope.rs` (`Fiber::diag` visibility widening only, Lot 5; exception `BR06b1-EX1`)
  - `test/cases/l6b1/**` (this slice's Room-1 cases and oracle snapshots only)
  - `test/parity/l6b1-s2.test.mjs`
  - `test/parity/exclusions.json` (V48-V50 registration, this slice's
    `pending-l6b1-s2` entries and their removal at exit only)
  - `DIVERGENCES.md` (V48-V50 rows for P-L6b1-1..3 only, per lane brief)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `size-budget.json`, `tools/**`
  - `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `host/**`, `wit/**`, `harness/**`
  - `kernel/src/cmd/**`, `kernel/src/fiber/arith.rs`, `kernel/src/limits.rs`,
    `kernel/build.rs`, `kernel/src/mem/**`
  - `test/cases/**` outside `test/cases/l6b1/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `test/parity/exclusions.json` entries for cases outside this slice
  - `kernel/src/fiber/vm.rs` beyond dispatch arms and `mod` declarations
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- BR06b1-EX1 (scope exception, requested; conductor `acknowledge` pending): `kernel/src/fiber/scope.rs` is
  not an S2 path (spec §3.1). Reason: `Fiber::diag` was `pub(super)`, private to the `vm` subtree, so the
  `fiber`-level `let`/`getopts` modules could not reuse it and each would have needed its own copy of the
  diagnostic writer (R1 Blocking 1). Impact: one visibility word (`pub(in crate::fiber)`), no behaviour or size
  effect. Rollback: revert that line and re-add a module-local writer (about +300 B).
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree and branch; declare scope boundaries above. No exception declared.
- [x] **Lot 1 — Room 1 oracle prerequisite**
  - [x] Record cases 11-23 and 49-51 with the black-box oracle adapter.
  - [x] Register V48-V52 and `pending-l6b1-s2` entries (removed again at exit).
- [x] **Lot 2 — `let` builtin**
  - [x] `let_builtin.rs` over `Fiber::eval_arith_str`; `vm.rs` arm.
- [x] **Lot 3 — `getopts` builtin**
  - [x] `getopts.rs` stateless state machine; `vm.rs` arm.
- [x] **Lot 4 — Tests and size gate**
  - [x] Native unit tests (20), parity replay, direct divergence assertions.
  - [x] Merge `origin/main` (already up to date at fetch time), run `make size`
        (all rules pass; only the no-growth-over-base rows fail, as expected
        without a signed raise), bundle for the conductor.
- [x] **Lot 5 — Review R1 fix round** (`tmp/review-128-r1.out.md`)
  - [x] Dedupe `let_builtin::diag_line` onto `Fiber::diag` (`scope.rs`
        visibility widened to `crate::fiber`; it was private to the `vm`
        subtree).
  - [x] Single-pass `find_opt`; borrowed `getopts` scan outcome (no per-call
        copies of `?`, the option scalar or the rest).
  - [x] Recorded corners: `getopts-optind-unicode-ws`,
        `getopts-colon-option`, `let-quote-token` (strict) and
        `let-quote-adjacency` (registered V53, direct assertion).
  - [x] JS-whitespace prefix parse for `OPTIND`/`__GETOPTS_CHARINDEX`;
        unterminated-quote diagnostic in `let` over the evaluator payload.
  - [x] Native tests 12 `let` + 10 `getopts`; parity replay 22 pass / 7
        skipped / 0 fail; merged `origin/main`; `make size` ceilings pass,
        no-growth rows fail pending a signed raise (see `tmp/REPORT-fix.md`
        in the worktree).
- [x] **Lot 6 — Review R2 fix round** (`tmp/review-128-r2.out.md`)
  - [x] getopts cursor compared as `i64` before narrowing; scan of `OPTIND`/charindex values charged to work.
  - [x] Recorded `getopts-cursor-init` (oracle leaves `__GETOPTS_CHARINDEX` unset on invalid `OPTIND`).
  - [x] getopts reshaped (single decision path, shared `syntax::space`, byte search); see `tmp/REPORT-fix-r2.md`.
- [x] **Lot 7 — Review R3 fix round** (`conductor/web/review-128-r3-gpt.out.md`)
  - [x] Merged `origin/main` (`6711a0a0`); divergence rows renumbered V48-V53 after the
        V31-V36 collision with main. See `tmp/REPORT-fix-r3.md` in the worktree.
  - [x] Separate `getopts` argument charged to work before it is scanned or copied;
        destination-name validation moved after the initial work charge.
  - [x] Native (`getopts_separate_argument_is_charged_before_writing_state`) and JS
        work-budget regressions; `make size` ceilings and rules pass, no-growth
        rows await the conductor raise (amendment #139).
