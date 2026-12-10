# feat: L9b slice S2b — base64 + printf completion (split part 2 of 3)

## Objective
Implement the follow-up slice of L9b S2 (§§5.9, 5.11, 5.32 rows 7-8, 5.33, 5.34) that PR #108
(`feat/l9b-s2-num-time`, `seq`/`sleep`/`yes` + virtual-clock accessors) moved out to fit its stop
line: the new `base64` command over `Inputs` and the L8b kernel, and the `printf` pilot completion
(`-v` flag id, `HELP`, virtual `now_sec`, no-format-after-consumed-option status 1 per erratum E21).
Stacked on `feat/l9b-s2-num-time`. `date` + `support/date_parse` stay in the S2c follow-up.

## Scope / Guardrails
- Worktree `tmp/l9b-s2b`, branch `feat/l9b-s2b-base64-printf` (base `feat/l9b-s2-num-time`).
- Zero Python, no Docker. All text in English. No AI attribution in commits.
- Behaviour authority is the oracle cases recorded black-box with `tools/parity-record.mjs`; no
  reference source is read. Size tracked against the S2 core-delta stop line (§2.3) and the
  `size-budget.json` caps in `make size` (no-growth-over-base reported, not raised).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only spec §2.4 item 1: the coverage-count literal 227 → 230)
  - `kernel/src/cmd/base64.rs`, `kernel/src/cmd/printf.rs`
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
- `BR01-EX1` (review 118-r1 blocking 1): `kernel/src/fiber.rs` and
  `kernel/src/fiber/vars.rs` may change. Reason: case 22 steps 4-5 as recorded
  show `printf -v` chasing a nameref and `$a` reading the scalar set on an array
  name; spec section 5.11 stops the lane on a chasing snapshot and no section
  9.1 row covers the mismatch, so the behaviour is fixed instead of keying
  invented rows `P-L9b-18`/`P-L9b-19`. The chase needs the fiber-private
  nameref chain and subscript assignment, so it lands as the bounded
  `Fiber::assign_from_command` helper pre-authorised in spec section 3 /
  section 5.11; the scalar read lives in `vars.rs`. Impact: only `printf -v`
  assignment targets and plain reads of a name carrying both a scalar and an
  array change. Rollback: revert the exception commits; case 22 steps 4-5 then
  need spec rows before they can be keyed. The `declare -p` tail of case 22
  step 5 (and of the new case 26) is dropped instead: `declare -p` prints
  nothing for every variable in the kernel today (probed), and print-mode
  declare is the L6a lot's scope (`spec/lots/L6a.md` section 5.1), not S2b's;
  the nameref proof stays in the step output and the env snapshots.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm branch `feat/l9b-s2b-base64-printf` at `feat/l9b-s2-num-time` (PR #108 tip).
  - [x] Baseline gzip size of `kernel.core.wasm` recorded (402558 bytes before this slice).
- [ ] **Lot 1 — Kernel**
  - [ ] `base64` over `Inputs` (`Dash::Stdin`) and `crate::base64` with the §5.9 error table.
  - [ ] `printf`: `flags: &["-v"]`, `HELP` + `wants_help`, `now_sec = virt_ms()/1000`,
    `-v var` assignment with identifier/readonly errors (§5.11, E21).
  - [ ] Coverage count 227 → 230.
  - [ ] Lot gate: `cargo test` for touched modules.
- [ ] **Lot 2 — Oracle cases and tests**
  - [ ] `test/cases/l9b-s2/` cases 01, 02, 15-18, 21-24, 35 recorded black-box; parity replay,
    direct tests (case 25 printf-`T` steps, base64 limit rows) and Group D case 22
    per-step proof with negative control green.
  - [ ] Registry assertions updated (`test/l1b-exec`, `test/l2`, direct registry test).
- [ ] **Lot N — Final validation**: narrow tests build green, `make size` caps pass
  (no-growth delta reported), results in `tmp/REPORT.md`; conductor removes
  `BRANCH.md` before merge.
