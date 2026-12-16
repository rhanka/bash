# Feat: L6b-1 S6 complete and compopt (slice S6)

## Objective
Build slice S6 of lot L6b-1 (`spec/lots/L6b-1.md` section 5.7): the
`complete` and `compopt` builtins store completion specs in `Vm` and print
them with `complete -p`; nothing ever runs a completion. This lane works on
`feat/l6b1-s6-complete` from `origin/main`, which already carries the merged
S6 kernel (`kernel/src/fiber/complete.rs`, `completion.rs`, the Vm
registry), so the lane re-verifies the slice against fresh black-box oracle
cases in `test/cases/l6b1-s6/` and fixes any divergence those cases expose.

## Scope / Guardrails
- Scope limited to slice S6 as specified in `spec/lots/L6b-1.md` sections
  3.1, 4.2, 4.5, 4.7 and 5.7.
- Make-only workflow; branch work in worktree `tmp/l6b1-s6`.
- Commits via local clone (no push, no PR); no AI/agent attribution.
- Zero Python. All new text in English.
- Clean room: oracle behaviour only by running the parity adapter; no
  reference sources are read.

## Measured first (spec section 3, measure-first step)
Measured on this slice base before any feature change:

- Stored tables (`kernel/src/fiber/completion.rs`, already present on the
  base): `COMP_ACTIONS` 24 names = 181 B, `COMPGEN_OPTS` 7 names = 63 B,
  `COMPLETE_OPTS` 8 names = 70 B; 314 B of NUL-joined stored data in total.
- Shell-word quoting helper (`quote_shell_word` in
  `kernel/src/fiber/xform.rs`, section 4.7): already present on the base
  (1100 source chars for the function, plus `ctrl`, `shell_word_bare`,
  `quote_single` and `octal` helpers); reused as-is, nothing created.
- Baseline core (unmodified base, `node tools/build.mjs` under the 8G
  scope): `dist/js/kernel/kernel.core.wasm` 1576171 B raw,
  `gzip -9c` 636616 B.
- Baseline R4 panic sites in `kernel/src` (`tools/size-gate.mjs` rules.r4):
  3593. New code in this lane adds zero panic sites.
- Size cap for this slice (amendment A1): +10700 B raw / +4200 B gzip over
  the lane base. Changed-line estimate 850, hard cap 1000 (tests and case
  snapshots excepted from the per-commit 150-line cap).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/complete.rs`
  - `kernel/src/fiber/complete_tests.rs`
  - `kernel/src/fiber/completion.rs`
  - `kernel/src/fiber/vm.rs` (S6 dispatch arms, mod declarations and the
    `Vm.comps` / `Vm.comp_default` fields with their `ShellState` clone)
  - `kernel/src/fiber.rs` (one mod line)
  - `kernel/src/fiber/xform.rs` (`quote_shell_word` only; already on base)
  - `test/cases/l6b1-s6/**` (this lane's oracle cases and snapshots)
  - `test/parity/l6b1-s6.test.mjs`
  - `test/parity/exclusions.json` (removal of own `pending-l6b1-s6` only)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/src/cmd/**`, `kernel/src/mem/**`, `kernel/src/shell.rs`,
    `kernel/src/fs.rs`, `kernel/src/limits.rs`, `kernel/build.rs`,
    `host/**`, `wit/**`, `tools/**`, `harness/**`, `DIVERGENCES.md`
  - `kernel/src/fiber/compgen.rs` (PR #138, not merged; no dependency)
  - `size-budget.json` (never edit)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `test/l2*.test.mjs`, `test/l3-coverage.test.mjs` (coverage counts and
    the l2 tail `names.slice(181)` only, if coverage ids change)
  - `test/cases/l6b1/**` (never hand-edited; snapshots are Room-1 records)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l6b1-s6` and measure tables/helper (above).
  - [x] Confirm scope boundaries; no `BRxx-EXn` exceptions needed.
- [x] **Lot 1 — S6 registry behaviour**
  - [x] Record oracle cases under `test/cases/l6b1-s6/` by running the adapter.
  - [x] Kernel reproduces every snapshot; fixed three divergences the new
        cases exposed: repeated `-A` actions accumulate, dash-led target
        names print after a `--` separator, and any `compopt` touch dedupes
        the `-o` option list (first occurrence wins).
- [x] **Lot N — Final validation**
  - [x] `cargo test -p sentropic-bash-kernel --lib`: 1067 passed; with
        `--features test-commands`: 1113 passed (1 ignored each).
  - [x] `node tools/build.mjs`; the brief's node suites: 1874 tests,
        1629 passed, 0 failed, 245 skipped.
  - [x] Core after fixes: 1577174 B raw (+1003 B), `gzip -9c` 636988 B
        (+372 B) vs the baseline above; both inside the A1 caps
        (+10700 B raw / +4200 B gzip). R4 panic sites unchanged at 3593;
        named-core rules r1=42/49, r6=20/21, r10=265/266.
    The size gate's base comparison fails only on growth
    (core/p-total/p-cold +261 B gz by the gate measure; needs a raise
    record at merge, `size-budget.json` untouched here).
  - [x] Deliver `tmp/lane.bundle` and `tmp/REPORT.md`; do not push.
