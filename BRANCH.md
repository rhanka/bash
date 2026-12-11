# feat: L9b slice S2d — printf completion (split part 3 of 3)

## Objective
Land §5.11 `printf` completion on top of `feat/l9b-s2b-base64-printf` (PR #118, merged on
`main` through merge-train #136): `-v` in the coverage flags, the §5.34 `HELP` text, the
virtual now for `%(…)T`, and `-v var` as the plain env assignment the spec orders.
Stacked on that tip; `date` + `support/date_parse` stay in the S2c follow-up.

## Scope / Guardrails
- Worktree `tmp/l9b-s2d-printf`, branch `feat/l9b-s2d-printf`, `origin/main` merged in the lane
  clone before the first commit (main was already an ancestor of the stacked tip).
- Zero Python, no Docker, no `/tmp`. All text in English. No AI attribution in commits.
- Behaviour authority is the oracle recorded black-box with `tools/parity-record.mjs`; no
  reference source is read.
- Size: the `size-budget.json` caps and rule ceilings in `make size` must pass; no-growth-over-base
  is reported, not raised (the lane brief waives it).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/printf.rs` (all of §5.11 items 1-4)
  - `kernel/src/cmd/mod.rs` (spec §2.4 item 1: the `COVERAGE_FEATURES.len()` literal and the
    generated `COVERAGE_BY_NAME` index it pins, regenerated from the built registry)
  - `test/cases/l9b-s2/**` (cases 21-24, the `printf` step of 01-help and 02-coverage)
  - `test/parity/l9b-s2.test.mjs`, `test/l9b-s2-direct.test.mjs`
  - `test/l2.test.mjs`, `test/l1b-exec.test.mjs` (spec §2.4 item 4)
  - `test/l9b-s1-direct.test.mjs` (same item 4: it also pins the coverage-feature count)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`,
    `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`, `kernel/src/limits.rs`,
    `kernel/src/num/**`, `kernel/src/format/**`, `kernel/src/base64.rs`, `kernel/src/regex/**`,
    `kernel/src/glob/**`, `kernel/src/fiber/**`, `kernel/src/fiber.rs`, every other file of
    `kernel/src/cmd/` (including `support/**`), `host/**`, `types/**`, `wit/**`, `tools/**`,
    `harness/**`, `DIVERGENCES.md`, `test/parity/exclusions.json`, `size-budget.json`,
    `spec/lots/L9b.md`
- **Conditional Paths (allowed only with explicit exception when not already listed)**:
  - None.
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden
    path, with reason, impact and rollback. The only pre-authorised candidate of spec §3
    (`Fiber::assign_from_command`, and only if the function-local gate fails) is **not** used:
    case 22 step 0 passes with the plain env set, so `kernel/src/fiber*` stays untouched.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- **STOP LINE (spec §5.11 + §9.3 item 8), lane report section "Open divergences"**: the recorded
  oracle chases the nameref and reads the scalar beside an array; the spec orders the plain env
  set with no chase. The two rows of §6.2 case 22 — `a=(one two); printf -v a newval` (reference
  `[newval][one][two]`, our kernel `[one][one][two]`) and
  `declare -n r=target; target=old; printf -v r newval` (reference `[newval][newval]declare -n
  r="target"`, our kernel `[][old]` plus `bash: typeset: -p: invalid option`, status 2) — are
  **not** landed: their fixes live in `kernel/src/fiber/vars.rs` (scalar-before-array read) and
  `kernel/src/fiber.rs` (nameref chase), both read-only here, and `declare -p` is a pre-existing
  pilot gap outside this lot. Per §1/§5.11 a chasing snapshot stops the lane instead of being
  amended or keyed by a row the spec does not propose. Case 22 carries only the four rows this
  slice reproduces; the conductor either signs a variance + spec amendment for the fibre paths or
  maps a divergence row.
- Rejected alternative: the moved-out `tmp/printf-followup.patch` implemented that chase through
  `Fiber::assign_from_command` + two `fiber/vars.rs` edits under `BR01-EX1`; review 118-r2/r3
  rejected it as a forbidden-path change and the exception is withdrawn on the base branch. This
  slice re-derives `printf.rs` from the spec instead and does not resurrect it.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Clone in `tmp/lane-clone`, shared target symlinks, `origin/main` merged.
  - [x] Baseline on the merged tree: core gzip 443572 B, R4 3475, named-core rules
    r1 34 / r3 41 / r5 0 / r6 20 / r10 265.
- [x] **Lot 1 — Oracle cases**
  - [x] `test/cases/l9b-s2/21-printf-v-basic` (5 steps), `22-printf-v-scope` (4 reachable steps),
    `23-printf-v-errors` (5), `24-printf-forms` (8) written and recorded black-box; every other
    S2 snapshot re-recorded unchanged.
  - [x] `printf` steps added to `01-help` and `02-coverage`.
- [x] **Lot 2 — Kernel**
  - [x] `printf`: `flags: &["-v"]`, `HELP`, `now_sec = virt_ms()/1000`, `-v`/`--` scan with the
    §5.11 error order, plain env assignment, read-only check after formatting.
  - [x] Coverage literal 261 → 262 and the generated by-name index regenerated.
  - [x] Lot gate: `cargo test --release -p sentropic-bash-kernel --lib cmd::` green (40).
- [x] **Lot 3 — Tests**
  - [x] Parity replay green (26 cases, 25 passed, 1 pre-existing exclusion `S-L9b-4`);
    `test/l2`, `test/l1b-exec`, `test/l9b-s1-direct`, `test/l9b-s2-direct` updated and green.
  - [x] Case 25 direct asserts for `printf '%(…)T'` on `-1`/`-2` (S-L9b-1).
- [ ] **Lot N — Final validation**
  - [ ] `make size` on the merged tree: caps and r1-r10 pass (no-growth-over-base reported).
  - [ ] Results in `tmp/REPORT.md`; conductor removes `BRANCH.md` before merge.
