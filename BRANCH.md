# Fix: shipped engine glob and brace parity

## Objective
Align three shipped-engine expansion behaviours with just-bash 3.6.0: empty-word fields (`''$x`), pathname
bracket negation in repeated glob words (`a[^b] a[!b]`), and globbing of brace-expanded fields (`k{1,2}*`).
Record the escaped brace comma (`{a\,b,c}`) as a divergence that keeps the GNU bash behaviour.

## Scope / Guardrails
- Scope limited to the shipped expansion path (`kernel/src/fiber`), its parity cases and the divergence ledger.
- Branch work in worktree `tmp/glob-parity`.
- No AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/expand.rs`
  - `kernel/src/fiber/split.rs`
  - `kernel/src/fiber/glob_walk.rs`
  - `kernel/src/fiber/subst_tests.rs`
  - `test/cases/glob-brace-parity/**`
  - `test/parity/glob-brace-parity.test.mjs`
  - `test/parity/exclusions.json`
  - `DIVERGENCES.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/**` (other files)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/glob-parity` and scope boundaries.
- [x] **Lot 1 — Expansion fixes**
  - [x] Bracket negation `[!x]` in pathname globs; per-field match deduplication.
  - [x] No field for an all-empty word with an unquoted expansion (non-empty `IFS`).
  - [x] Glob brace-expanded fields unless the word has a quoted part outside its braces.
  - [x] Oracle-recorded cases `test/cases/glob-brace-parity`, unit test, V109 row.
- [ ] **Lot N — Final validation**
  - [ ] CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
