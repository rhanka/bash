# Perf: SZ-core pass 2 — shrink largest kernel functions, no behaviour change

## Objective
Reduce `gzip -9` size of `dist/js/kernel/kernel.core.wasm` by shrinking the
largest kernel functions ranked in pass 1 (PR #96) without any behaviour
change. Keep only changes that save gzip bytes after `node tools/build.mjs`.

## Scope / Guardrails
- Scope limited to `kernel/src/**`, `test/**`, `BRANCH.md`.
- Size only: split giant matches into table-driven code, share duplicated
  arms, outline cold error paths into `#[cold] #[inline(never)]` helpers,
  de-monomorphize, avoid inlining large helpers into several callers.
  Reuse existing kernel helpers; no new generic abstractions.
- Make-only workflow; branch work in worktree `tmp/sz-core2`.
- Zero Python. All new text in English.
- One cargo compilation at a time machine-wide; release builds only.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/**`
  - `test/**`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `bench/**`
  - `host/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - (none beyond forbidden defaults in `harness.profile.json`)

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Record baseline gzip bytes and R4 panic-site count.
  - [ ] Confirm scope boundaries; no exceptions needed.
- [ ] **Lot 1 — Shrink top functions**
  - [ ] Measure each change with `gzip -9c dist/js/kernel/kernel.core.wasm | wc -c` after `node tools/build.mjs`; keep only gzip wins.
  - [ ] Run touched-module cargo tests and touched-area parity tests per change.
- [ ] **Lot 2 — Final validation**
  - [ ] Last state builds (`node tools/build.mjs`) and passes touched tests.
  - [ ] Report in `tmp/REPORT.md`: bytes saved per commit, R4 delta, remaining candidates.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
