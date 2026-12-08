# Fix: SZ-0b bench harden (Carbon CHANGES-REQUIRED)

## Objective
Address every blocking finding from tmp/carbon-review.md for PR #84 on branch fix/sz-0b-harden (Room 2 BUILD lane, BR80).

## Scope / Guardrails
- Scope limited to bench/**, .github/workflows/bench.yml, .github/CODEOWNERS (move from CODEOWNERS), Makefile bench target, and test/sz-0b-*.test.mjs.
- Make-only workflow; branch work in worktree tmp/sz-0b-h.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- No new dependency. Never write under /tmp. Never read tmp/refs/ or tmp/bench-engines/.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `bench/**`
  - `.github/CODEOWNERS`
  - `.github/workflows/bench.yml`
  - `Makefile`
  - `test/sz-0b-bench.test.mjs`
  - `test/sz-0b-speed-gate.test.mjs`
  - `BRANCH.md`
  - `tmp/REPORT.md`
- **Forbidden Paths (must not change in this branch)**:
  - `package.json`
  - `LICENSE`
  - `.githooks/**`
  - `kernel/**`
  - `host/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `CODEOWNERS` (deletion via move to .github/CODEOWNERS)
- **Exception process**:
  - Declare exception ID `BR80-EX1` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- BR80-EX1: Makefile + .github/workflows/bench.yml are forbidden defaults (harness.profile.json) but required by task items 2-3 (base-first build, base judges, paths extension). Impact: bench gate hardening only; no runtime behavior change. Rollback: revert those two files.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree tmp/sz-0b-h and branch fix/sz-0b-harden from main.
  - [x] Confirm scope boundaries and declare BR80-EX1 exception.
- [ ] **Lot 1 — Clean room + CODEOWNERS + speed-gate**
  - [ ] Items 1, 2, 5, 6, 8, 9 fixes + tests.
  - [ ] Lot gate: node --test test/sz-0b-*.test.mjs
- [ ] **Lot 2 — Bench workflow + measurement**
  - [ ] Items 3, 4, 7 fixes + tests.
  - [ ] Lot gate: node --test test/sz-0b-*.test.mjs
- [ ] **Lot N — Final validation**
  - [ ] node --test test/sz-0b-*.test.mjs
  - [ ] tmp/REPORT.md (<=15 lines, findings, files, tests, commit plan JSON)
  - [ ] Owner sign-off; remove BRANCH.md in the last commit before merge.
