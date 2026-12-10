# feat: L9b slice S2b — base64 completion (split part 2 of 3)

## Objective
Implement the follow-up slice of L9b S2 (§§5.9, 5.32 rows 7-8, 5.33, 5.34) that PR #108
(`feat/l9b-s2-num-time`, `seq`/`sleep`/`yes` + virtual-clock accessors) moved out to fit its stop
line: the new `base64` command over `Inputs` and the L8b kernel.
Stacked on `feat/l9b-s2-num-time`. `printf` completion (§5.11) moved out again to
`tmp/printf-followup.patch` (review 118-r2: the combined slice was over the §2.3 stop line and the
`printf -v` nameref chase landed in the forbidden `fiber` paths); `date` + `support/date_parse`
stay in the S2c follow-up. The only `printf.rs` change kept here is the pilot frame refactor
(output fields stored plainly instead of one `Option` slot, behaviour unchanged), which the
size gate's r10 ceiling requires once base64 lands.

## Scope / Guardrails
- Worktree `tmp/l9b-s2b`, branch `feat/l9b-s2b-base64-printf` (base `feat/l9b-s2-num-time`).
- Zero Python, no Docker. All text in English. No AI attribution in commits.
- Behaviour authority is the oracle cases recorded black-box with `tools/parity-record.mjs`; no
  reference source is read. Size tracked against the S2 core-delta stop line (§2.3) and the
  `size-budget.json` caps in `make size` (no-growth-over-base reported, not raised).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only spec §2.4 item 1: the coverage-count literal 227 → 230)
  - `kernel/src/cmd/base64.rs`
  - `kernel/src/cmd/printf.rs` (only the pilot frame refactor above; no §5.11 behaviour)
  - `test/cases/l9b-s2/**`, `test/parity/l9b-s2.test.mjs`,
    `test/l9b-s2-*.test.mjs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (only spec §2.4 item 4)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`,
    `LICENSE`, `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`,
    `kernel/src/limits.rs`, `kernel/src/num/**`, `kernel/src/format/**`,
    `kernel/src/base64.rs`, `kernel/src/regex/**`, `kernel/src/glob/**`,
    `kernel/src/fiber/**`, `kernel/src/fiber.rs`, every other file of
    `kernel/src/cmd/` (including `support/**`), `host/**`, `types/**`, `wit/**`,
    `tools/**`, `harness/**`, `DIVERGENCES.md`, `test/parity/exclusions.json`,
    `size-budget.json`, `spec/lots/L9b.md`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None for this slice.
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- printf follow-up (118-r2): the `BR01-EX1` exception for the `printf -v` nameref chase
  in `kernel/src/fiber.rs` and `kernel/src/fiber/vars.rs` is withdrawn with printf to
  `tmp/printf-followup.patch`. Those paths stay forbidden here; the follow-up needs a spec
  amendment or a conductor-signed exception before it touches them (spec section 3 forbids
  them, section 5.11 orders no nameref chase, and the pre-authorised helper covers only a
  failing function-local gate).

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm branch `feat/l9b-s2b-base64-printf` at `feat/l9b-s2-num-time` (PR #108 tip).
  - [x] Baseline gzip size of `kernel.core.wasm` recorded (402558 bytes before this slice).
- [ ] **Lot 1 — Kernel**
  - [ ] `base64` over `Inputs` (`Dash::Stdin`) and `crate::base64` with the §5.9 error table.
  - [ ] `printf` pilot frame refactor only (plain output fields, no §5.11 behaviour), for r10.
  - [ ] Coverage count 227 → 229.
  - [ ] Lot gate: `cargo test` for touched modules.
- [ ] **Lot 2 — Oracle cases and tests**
  - [ ] `test/cases/l9b-s2/` cases 01, 02 (base64 parts), 15-18, 35 recorded black-box; parity
    replay and direct tests (base64 limit rows) green. Printf cases 21-24 and 26 moved to
    `tmp/printf-followup.patch`.
  - [ ] Registry assertions updated (`test/l1b-exec`, `test/l2`, direct registry test).
- [ ] **Lot N — Final validation**: narrow tests build green, `make size` caps pass
  (no-growth delta reported), results in `tmp/REPORT.md`; conductor removes
  `BRANCH.md` before merge.
