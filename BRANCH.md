# Feat: L6b-3 S6 (B6) — ordered help-topic index

## Objective
Index the 59 ordered help topics with their one-line synopses as a static
table, with literal lookup and L8a glob selection, ready for B2 to key its
help bodies on. No shipped bytes: the module stays unlinked until B1/B2.

## Scope / Guardrails
- Scope limited to lot L6b-3 slice S6 (B6) exactly as specified in
  `spec/lots/L6b-3.md` on `origin/spec/remaining`.
- Make-only workflow; branch work in worktree `tmp/plan-b6`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Stop line: 0 B gzip core. Line cap: 1000 changed lines outside
  `test/cases`, tests included.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/topics.rs`
  - `kernel/tests/l6b3-s6.rs`
  - `test/l6b3-s6.test.mjs`
  - `test/parity/l6b3-s6.test.mjs`
  - `test/registry/l6b3-s6.json`
  - `test/cases/l6b3-s6/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `spec/lots/**`
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
  - every other file owned by another L6b-3 row
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/plan-b6` on `feat/l6b3-s6`.
  - [x] Confirm scope boundaries; no `BRxx-EXn` exceptions needed.
- [ ] **Lot 1 — Topics index (S6)**
  - [ ] `kernel/src/cmd/parts/topics.rs`: sorted `(topic, synopsis)` pairs,
    literal lookup, ordered iteration, L8a glob selection.
  - [ ] Lot gate: `cargo test` for the slice + kernel lib tests.
- [ ] **Lot N — Final validation**
  - [ ] `node tools/build.mjs`; core gzip delta vs `origin/main` reported.
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
