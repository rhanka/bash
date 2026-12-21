# feat: grep quoted file-pattern globs and recursive walk limits

## Objective
Slice 2 of REPORT-parity-inventory section 4: implement quoted file-pattern globbing in `grep`
(`'*.txt'`, `'t/**/*.txt'`, `'t/[!a]'`, zero-match exit 1) and enforce `maxGlobOperations` /
`maxArrayElements` in the recursive walk, enabling cases `l9a1/s2-13..18,20` against the
just-bash 3.6.0 oracle snapshots.

## Scope / Guardrails
- Scope limited to `grep` operand expansion and walk limit counting.
- Make-only workflow; branch work in worktree `tmp/<slug>`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Oracle semantics are black-box probed (quoted patterns are matched by the oracle's own
  single-directory / `**` decomposition, dotfiles included, `**` only as a substring split);
  no reference source is read or copied. Existing `grep_walk` segment matcher is reused.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/grep.rs`
  - `kernel/src/cmd/parts/grep_walk.rs`
  - `test/parity/l9a1-s2.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `tools/**`
  - `test/cases/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline and constraints**
  - [x] Confirm worktree `tmp/<slug>` and `harness check branch`.
  - [x] Confirm scope boundaries; no `BRxx-EXn` exceptions needed.
- [ ] **Lot 1 — Walk limit counting**
  - [ ] Tick `maxGlobOperations` per recursive-walk root, listing, and examined entry.
  - [ ] Count collected files against `maxArrayElements` in the recursive walk.
  - [ ] Lot gate: kernel grep tests compile and pass.
- [ ] **Lot 2 — Quoted file-pattern globbing**
  - [ ] Single-directory patterns (`*.txt`, `t/*`, `./*.txt`, absolute) with oracle matcher.
  - [ ] `**` patterns via recursive walk matched on the basename after the first `**`.
  - [ ] Zero-match glob operands vanish silently (exit 1 when nothing else selects).
- [ ] **Lot 3 — Tests and parity enablement**
  - [ ] Unit tests in `kernel/src/cmd/grep.rs` (expansion, negation, `**`, zero-match, literals, limits).
  - [ ] Enable `l9a1/s2-13..18,20` in `test/parity/l9a1-s2.test.mjs`.
  - [ ] Lot gate: `cargo test`, `node tools/build.mjs`, parity suites, size gate, attribution check.
- [ ] **Lot N — Final validation**
  - [ ] `make check`
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
