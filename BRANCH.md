# feat: L9b slice S2 follow-up — date and support/date_parse (split part 3 of 3)

## Objective
Implement the `date` part of L9b slice S2 (spec sections 5.8, 5.8.1, 5.32 rows 5-6,
5.33, 5.34 and the section 6.2 date cases) from the follow-up patch that PR #108
moved out to fit its stop line: `date` plus `support/date_parse`, stacked on
`feat/l9b-s2-num-time`. One new name (`date`), four new flag ids (`-d -u -I -R`).

## Scope / Guardrails
- Worktree `tmp/l9b-s2c`, branch `feat/l9b-s2c-date` (base `feat/l9b-s2-num-time`, PR #108).
- Zero Python, no Docker. All text in English. No AI attribution in commits.
- Behaviour authority is the oracle cases recorded black-box with `tools/parity-record.mjs`; no reference source is read. Size tracked against the 4500 slice cap and the 1200 hand-written line stop line of spec section 2.3.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only spec §2.4 item 1: the coverage-count literal)
  - `kernel/src/cmd/date.rs`
  - `kernel/src/cmd/support/date_parse.rs`
  - `kernel/src/cmd/support/mod.rs` (only the `date_parse` module line, §2.4 item 3)
  - `test/cases/l9b-s2/**`, `test/parity/l9b-s2.test.mjs`,
    `test/l9b-s2-*.test.mjs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (only spec §2.4 item 4)
  - `spec/lots/L9b.md` (only the narrow `unverified` amendments of spec §3, if a recording pins one)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`,
    `LICENSE`, `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`,
    `kernel/src/limits.rs`, `kernel/src/num/**`, `kernel/src/format/**`,
    `kernel/src/base64.rs`, `kernel/src/regex/**`, `kernel/src/glob/**`,
    `kernel/src/fiber/**`, `kernel/src/fiber.rs`, every other file of
    `kernel/src/cmd/` (including the other `support/` files),
    `host/**`, `types/**`, `wit/**`, `tools/**`, `harness/**`, `DIVERGENCES.md`,
    `test/parity/exclusions.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None for this slice.
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- Exception `BR01-EX1` (review 127 size saving 3, fix lane): reason — the
  resume-then-box-suspend tail repeats per command start; impact — one
  generic `finish_frame` helper in `kernel/src/cmd/mod.rs` adopted by the
  eight identical tails (`date`, `cut`, `sleep`, `basename`, `grep`, `wc`,
  `env`, `support/slice`), mechanical only, no behaviour change; rollback —
  revert the saving-3 commit.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm branch `feat/l9b-s2c-date` stacked on `feat/l9b-s2-num-time` (PR #108).
  - [x] Baseline gzip size of `kernel.core.wasm` recorded (402558 bytes).
- [ ] **Lot 1 — Kernel support**
  - [ ] `support/date_parse` (date grammar §5.8.1, errata E22 bounds).
  - [ ] Coverage count recomputed (227 + 4 date flags = 231 on this base).
  - [ ] Lot gate: `cargo test` for touched modules.
- [ ] **Lot 2 — Commands (this PR)**
  - [ ] `date` (word scan §5.8.2, virtual clock §5.8.0, limits §5.32 rows 5-6).
  - [ ] Lot gate: `node tools/build.mjs` green.
- [ ] **Lot 3 — Oracle cases and tests**
  - [ ] `test/cases/l9b-s2/` date cases recorded black-box; parity replay and
    direct tests green; registry assertions updated; Group D cases proved by
    exact per-step direct assertions plus negative controls.
- [ ] **Lot N — Final validation**: narrow tests, size/R4 reported in
  `tmp/REPORT.md`; conductor removes `BRANCH.md` before merge.
