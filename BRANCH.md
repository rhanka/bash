# Lot L9a-1 slice S4: `tr` (and `expr`, deferred to a follow-up)

## Objective
Register the `tr` kernel command per `spec/lots/L9a-1.md` sections 5.4, 5.6 and 5.7, passing the `tr` cases of slice S4 (`test/cases/l9a1/s4-*` numbers 01–23 and 38–41). The `expr` half of the slice (cases 24–37 and 42–46) is deferred to a follow-up under spec section 2.2: `tr` and `expr` together exceed the 1,200-changed-lines slice cap, and section 2.2 names `expr` as the item that moves.

## Scope / Guardrails
- Scope limited to slice S4 (`tr`, `expr`) of lot L9a-1.
- Make-only workflow; branch work in worktree `tmp/l9a1-s4` (branch `feat/l9a1-s4`).
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Clean room: behaviour from the lot spec, the recorded cases in `test/cases/l9a1/s4-*` and black-box runs of the parity tooling only. No reference source is read.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/tr.rs`
  - `kernel/src/cmd/expr.rs`
  - `kernel/src/cmd/mod.rs` (only the `COVERAGE_FEATURES.len()` literal: +4 for the `tr` flags)
  - `test/parity/l9a1-s4.test.mjs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (expected `getCommandNames()` lists; in `test/l2.test.mjs` also the `coverageFeatures()` length and `names.slice(181)` assertions, +4)
  - `BRANCH.md`
  - `test/cases/l9a1/s4-*` (read-only here: cases and snapshots were committed by Room 1 before this slice opens; the builder never edits them)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`, `kernel/src/limits.rs`, `kernel/src/regex/**`, `kernel/src/num/**`, `kernel/src/fiber/**`, `kernel/src/glob/**`, every other file of `kernel/src/cmd/**` (including `kernel/src/cmd/support/**`), `host/**`, `types/**`, `wit/**`, `tools/**`, `harness/**`, `test/parity/exclusions.json`, `DIVERGENCES.md` (divergence rows are registered by the conductor), `bench/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none for this slice (the `kernel/src/glob/**` exception `BR<n>-EX1` belongs to slice S2)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- Note: `Fail::CmdLimit` and `kernel/src/cmd/support/` are already on `main`; this slice reuses the support helpers (`help`, `unknown_option`, `invalid_bundle_opt`, `usage_error`, `limit`, `wants_help`) and adds nothing there. The deferred `expr` follow-up uses checked `i64` operations plus exact digit-string comparison; no new numeric module.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree and branch `feat/l9a1-s4` from `origin/main`.
  - [x] Confirm scope boundaries; no scope exception needed for S4.
  - [x] Record baseline `gzip -9c dist/js/kernel/kernel.core.wasm | wc -c` and R4 panic-site count.
- [ ] **Lot 1 — `tr`**: option scan (anywhere before `--`, `--help` anywhere), SET expansion (classes, escapes, octal, ranges, repeats, equivalents) with the section 5.6 limit order, delete/squeeze/translate over UTF-8 scalar characters with raw-byte preservation.
  - [ ] Lot gate: narrow parity cases `s4-01` to `s4-23` and §6.5 cases 38 to 41 pass.
- [ ] **Lot 2 — `expr` (deferred to follow-up)**: precedence parser with evaluation during parsing, `|`/`&` short-circuit, exact integer comparisons, checked `i64` arithmetic, `:`/`match` anchoring in `BreDialect::Expr`, keyword operands, `index` work charge.
  - [ ] Lot gate of the follow-up: narrow parity cases `s4-24` to `s4-37` and §6.5 cases 42 to 46 pass.
- [ ] **Lot 3 — Registration**: `COVERAGE_FEATURES.len()` 225 to 229, command-name lists gain `expr` and `tr`.
- [ ] **Lot N — Final validation**
  - [ ] `node tools/build.mjs` builds; narrow tests only (no full `make check`, no benchmark series).
  - [ ] Size and R4 deltas recorded in `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
