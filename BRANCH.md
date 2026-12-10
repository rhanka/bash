# Feature: L6a-1b declaration completion, first PR (local and array operands)

## Objective
Land the first sequential PR of slice L6a-1b per the amended `spec/lots/L6a.md`
(§2.4, §2.4.1, §9.5 on `origin/main`, PR #121): apply
`tmp/local-array-followup.patch` from the L6a-1a tree, i.e. the `local`
completion (§5.2), declaration subscript and array-target operands with
indexed/associative conversion checks, nameref resolution on declaration
writes, and declared-unset/`SavedCell` declared/exported restoration.
Cases `03`, `05`, `05b`, `06`, `07`, `16`, `52` land with it. Per §9.5 the
rows converted or deleted atomically in this PR are `V32` and `V34`
(→ permanent `sandbox`/`upstream-defect` declare scope), `V36`
(→ permanent `upstream-defect`), `V39` and `V40` (deleted); `V41` stays in
deferred form until `V37` listings land in a later L6a-1b PR, and `V31`,
`V33`, `V35`, `V37`, `V38` stay deferred. Later L6a-1b PRs, in spec order:
`declare-g-caps` patch, `readonly`/`export` patch, listing formatters.

## Scope / Guardrails
- Scope limited to the declaration builtins in the `no_std` kernel; zero host JavaScript bytes.
- Branch work in worktree `tmp/l6a-1b` on `feat/l6a-1b`, stacked on `feat/l6a-1`
  (L6a-1a, PR #99); commits land through a local clone bundle (conductor fetches).
- No AI/agent attribution in commits; English messages; each commit at most 150 changed lines.
- Zero Python. Release builds only, one cargo compilation machine-wide.
- PR budget: at most 1,300 changed lines (target) / 1,500 (hard cap) for the
  whole PR; incremental core at most +15,000 B raw / +6,000 B gzip over the
  L6a-1a base (994,305 raw / 402,128 gzip by `gzip -9c` file method).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/scope.rs`
  - `kernel/src/fiber/array.rs`
  - `kernel/src/fiber/vars.rs`
  - `kernel/src/fiber/decl.rs`
  - `kernel/src/fiber/decl_tests.rs`
  - `test/cases/l6a/**`
  - `test/parity/l6a.test.mjs`
  - `test/parity/exclusions.json` (V32/V34/V36 conversions, V39/V40 deletions only)
  - `DIVERGENCES.md` (same rows only; V41 retained in deferred form)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `Cargo.toml`
  - `Cargo.lock`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `host/**`
  - `wit/**`
  - `tools/**`
  - `harness/**`
  - `kernel/src/limits.rs`
  - `kernel/src/mem/**`
  - `kernel/src/glob/**`
  - `kernel/src/regex/**`
  - `kernel/src/num/**`
  - `kernel/src/format/**`
  - `kernel/src/fs.rs`
  - `kernel/src/shell.rs`
  - `kernel/src/cmd/**`
  - `kernel/src/glue/**`
  - `kernel/src/fiber/syntax/**`
  - `kernel/src/fiber/sites.rs`
  - `kernel/src/fiber/xform.rs` (shared quoting moves with the caps patch)
  - `kernel/src/fiber.rs` (`Fail::DeclLimit` moves with the caps patch)
  - `test/cases/**` outside `test/cases/l6a/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/subst_tests.rs` (already excepted as BR06a1-EX1 in L6a-1a; not expected here)
- **Exception process**:
  - Declare exception ID `BR06a1b-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- Inherited from L6a-1a: `BR06a1-EX1` (`kernel/src/fiber/subst_tests.rs`, one
  assertion for the fatal direct readonly assignment) stays in force on the
  stacked base; no new exception is declared by this PR.
- Split order (amended spec §2.4): the three follow-up patches first, in the
  order `local-array`, `declare-g-caps`, `readonly`/`export`, then the
  listing formatters and remaining cases. This PR is the first of them.
  Outstanding `deferred-l6a-1b` rows for parts not yet landed are permitted
  in this intermediate PR (§2.4, §7 Gate 2); no row is converted or deleted
  before its final implementation and verification dependency land (§9.5).
- `V41` is retained in deferred form after this PR: the `SavedCell`
  restoration lands here, but the declared-unset printed form is observable
  only through the deferred `declare -p` listings (`V37`), so `V41` is
  deleted only in the later PR that retires `V37` and passes strict parity
  on Case `01` step `1#2` (§9.5).

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l6a-1b` on `feat/l6a-1b` stacked on L6a-1a and scope boundaries.
  - [x] Baseline build; record core gzip size (994,305 raw / 402,128 gzip) and R4 count.
- [ ] **Lot 1 — First L6a-1b PR: local-array patch**
  - [ ] `scope.rs`/`array.rs`/`vars.rs`: `SavedCell` declared/exported restoration, `DECLARED`/`INERT_NAMEREF` wiring.
  - [ ] `decl.rs`/`vm.rs`: `local` on the declaration engine, subscript operands, array-target scalar writes, conversion checks, fatal literal readonly, nameref resolution, `MAX_SAFE_INT` bound, integer subscript append pin.
  - [ ] Oracle cases `03`, `05`, `05b`, `06`, `07`, `16`, `52` recorded with the black-box adapter; direct assertions for `V32`, `V34`, `V36`.
  - [ ] Native tests restored (13 from the patch list in spec §2.4.1).
  - [ ] Rows `V32`/`V34`/`V36` converted, `V39`/`V40` deleted, `V41` retained deferred.
  - [ ] Lot gate (narrow): release build, `cargo test` for touched modules, `node --test test/parity/l6a.test.mjs`.
- [ ] **Lot N — Final validation**
  - [ ] Merge `origin/main`; run the size gate as CI does; every cap and rule
        passes except the §8.2 no-growth-over-base rows (reported, per brief).
  - [ ] Release build green; gzip delta and R4 delta recorded in `tmp/REPORT.md`.
  - [ ] Lane-clone commits (at most 150 lines each) bundled to `tmp/lane.bundle` for the conductor.
