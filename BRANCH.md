# feat: L9b slice S5c — touch follow-up (mkdir rm kept by parent PR #107)

## Objective
Land the `touch` slice split out of `feat/l9b-s5-create-remove` (PR #107) by
the 09/12 review: the patch `tmp/l9b-s5-touch.patch` of that lane, applied on
the kept base (mkdir, rm), adapted to the current code and to the L9b errata
E1-E26 on main (notably E16 for the `touch` scan rows and the round-2 field
bounds of section 5.8.1, with the `P-L9b-16` step in case 15). Spec contract:
spec/lots/L9b.md sections 5.8.1, 5.23, 5.33 and 6.5. The shared
`support/date_parse.rs` is created here by `touch`, the first slice to need
it, under erratum E3 (section 2.4 item 3; owner S2 rebases onto it);
`support/fs_err.rs` regains its section 4.2 `diag` helper, which the
round-2 fix of the parent had dropped with its only caller.

## Scope / Guardrails
- Scope limited to the Allowed Paths below; spec/lots/L9b.md is the contract.
- Make-only workflow; branch work in worktree `tmp/l9b-s5c` (branch
  `feat/l9b-s5c-touch`, stacked on `feat/l9b-s5-create-remove` = PR #107).
- Commits via the lane clone (`tmp/lane-clone`), at most 150 changed lines
  each, author/committer `Fabien Antoine <fabien.antoine@m4x.org>`, no
  AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Behaviour evidence: the lot spec rows (errata included), our case files,
  and black-box runs of `tools/parity-record.mjs` against the just-bash
  adapter. No reference source is read or copied.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only spec section 2.4 item 1: the
    `COVERAGE_FEATURES.len()` literal)
  - `kernel/src/cmd/support/mod.rs` (only the module line of `date_parse`)
  - `kernel/src/cmd/touch.rs`
  - `kernel/src/cmd/support/date_parse.rs`
  - `kernel/src/cmd/support/fs_err.rs` (only restoring the section 4.2
    `diag` helper)
  - `test/cases/l9b-s5/**`
  - `test/parity/l9b-s5.test.mjs`
  - `test/l9b-s5-*.test.mjs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (only spec section 2.4 item 4)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `DIVERGENCES.md` (rows are registered by the conductor, never here; the
    Group D row key for case 15 lives in `test/parity/l9b-s5.test.mjs`)
  - `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`,
    `kernel/src/limits.rs`, `kernel/src/num/**`, `kernel/src/format/**`,
    `kernel/src/base64.rs`, `kernel/src/regex/**`, `kernel/src/glob/**`,
    `kernel/src/fiber/**`, `kernel/src/fiber.rs`, every other file of
    `kernel/src/cmd/` (including `mkdir.rs`, `rm.rs` and the other support
    files), `host/**`, `types/**`, `wit/**`, `tools/**`, `harness/**`, and
    `test/parity/exclusions.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none beyond the Forbidden list above
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception declared.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b-s5c`, branch `feat/l9b-s5c-touch` on the
    parent `feat/l9b-s5-create-remove`; merge origin/main in the lane clone.
  - [x] Confirm scope boundaries; no `BRxx-EXn` exception needed.
  - [x] Baseline: `gzip -9c dist/js/kernel/kernel.core.wasm | wc -c` = 403859;
    R4 panic sites = 3466 (ceiling 3599).
- [x] **Lot 1 — Kernel**
  - [x] `kernel/src/cmd/support/date_parse.rs` (sections 5.8.1 and 5.23,
    round-2 field bounds: day 1-31, second 60 rejected, hour 24 only `24:00`).
  - [x] `kernel/src/cmd/support/fs_err.rs`: restore the section 4.2 `diag`.
  - [x] `kernel/src/cmd/touch.rs` (section 5.23, E16 scan rows) on the shared
    mkdir frame layout; coverage count 230 -> 234.
  - [x] Lot gate: release build (`node tools/build.mjs`) green; narrow
    `cargo test` for the touched modules green.
- [x] **Lot 2 — Cases and tests**
  - [x] Case files 13-17 in `test/cases/l9b-s5/`, touch rows restored in
    01-help and 02-coverage, snapshots recorded with the oracle.
  - [x] `test/parity/l9b-s5.test.mjs`: case 15 keyed `P-L9b-11`/`P-L9b-16`
    with the Group D direct assertions; recount 20 cases.
  - [x] `test/l9b-s5-direct.test.mjs`: stored touch times, `-a`/`-m`
    selectivity, dangling-link creation; restricted registry with `touch`.
  - [x] Registry assertions in `test/l1b-exec.test.mjs` / `test/l2.test.mjs`
    recomputed from the built registry (+4 touch flag ids).
  - [x] Lot gate: `node --test` on the touched test files green; negative
    control (strict replay of case 15 without its key fails only on the
    divergent steps) quoted in the report.
- [x] **Review r1 fix** — stamp seconds exactly two digits
  (`parse_stamp_ms`, unit + direct case); E3 citations replace the dropped
  identical-file rule here and in `date_parse.rs`; `num_at` folded into
  `digits`, `requires_arg` writes the letter byte, `touch` reuses
  `cmd_mkdir::begin` for operands/tasks.
- [x] **Lot N — Final validation**
  - [x] Size gate in the clone (`tmp/size-base` judges): every cap and rule
    passes except the no-growth-over-base rule (no signed raise yet; the
    measured delta is reported). R4 delta reported (production/test split).
  - [x] Bundle the branch for the conductor; write `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
