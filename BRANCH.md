# docs: L9b lot spec, remaining leaf tier-1 commands

## Objective
Write `spec/lots/L9b.md`, the lot spec for the leaf tier-1 commands that remain
after L9b-1 slices S1-S3 merged, split into parallel Ember build slices.

## Scope / Guardrails
- Scope limited to one new spec file and this branch file. No code, no cases.
- Make-only workflow; branch work in worktree `tmp/spec-l9b`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Behaviour evidence comes only from black-box oracle probes run in
  `tmp/probe/` (case files recorded with `tools/parity-record.mjs` against the
  just-bash adapter); no reference source was read.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `spec/lots/L9b.md`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/**`, `host/**`, `test/**`, `tools/**`, `harness/**`, `spec/lots/L9b-1.md`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md` (divergence rows are registered by the conductor, never here)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception declared.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/spec-l9b` (branch `spec/l9b`, at `origin/main`).
  - [x] Confirm scope boundaries; no `BRxx-EXn` exception needed.
- [x] **Lot 1 — Evidence**
  - [x] Tier-1 accounting against study 3.1, `spec/lots/L9b-1.md` and `main`.
  - [x] Black-box oracle probes in `tmp/probe/` (help, s1-s7, m1-m9, coverage).
- [x] **Lot 2 — Spec**
  - [x] Write `spec/lots/L9b.md` in commits of at most 150 changed lines.
  - [x] Lot gate: links, tables and case ids are internally consistent.
- [x] **Lot 3 — Review fixes** (`tmp/review.out.md`, CHANGES-REQUIRED)
  - [x] Align the spec with the kernel on `main` (help pattern, base64 limits, `Inputs`, lines, VFS args).
  - [x] Record every intended divergence (`P-L9b-16` added); add the Errata list for lanes S1-S7.
- [x] **Lot 4 — Review fixes, round 2** (GPT review of PR #103, CHANGES-REQUIRED)
  - [x] Positive Group D assertions, post-S5/S6 replay gate, narrow spec amendments, evidence downgrade.
  - [x] VFS semantics: chmod fresh stat, literal-key `cp`/`mv` checks, directory contract, traversal limits.
  - [x] Date field bounds probed in `tmp/probe-fix2/`; `mktemp` exhaustion status fixed; Errata extended.
- [x] **Lot 5 — Review fixes, round 3** (GPT review of PR #103, CHANGES-REQUIRED)
  - [x] S7 pending fixtures for Group D, amendment scope, direct-only cases, date approval, `cp`/`mv` mtimes.
  - [x] Errata extended for round 3; report in `tmp/REPORT-fix3.md`.
- [x] **Lot 6 — Review fixes, round 4** (GPT review of PR #103, CHANGES-REQUIRED)
  - [x] Cases 12 and 15 both pending Group D; separate fresh shell for the `$SECONDS` check.
  - [x] Errata extended for round 4; report in `tmp/REPORT-fix4.md`.
- [ ] **Lot N — Final validation**
  - [x] Bundle the branch for the conductor; write `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
