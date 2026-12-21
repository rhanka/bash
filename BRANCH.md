# Feat: Companion zstd PR 10a (review-387 round-1 fixes)

## Objective
Address review-387 round-1 changes-required findings on companion zstd PR 10a: raise the default decompression window cap to 128 MiB (window log 27, matching host zstd v1.5.7), remove the unregistered `ctx.limits?.maxZstdWindowBytes` lookup, and ignore RFC 8878 unused frame header bit 4 to match host zstd v1.5.7.

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Commits <= 150 changed lines (insertions + deletions), atomic, no AI/agent attribution.
- Zero Python, zero third-party dependencies, zero `node:*` imports in `src/`.
- Core (`kernel/**`, `host/**`, `wit/**`, `size-budget.json`, `.track/**`) stays untouched.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `packages/bash-companion/**`
  - `test/companion*.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/**`
  - `host/**`
  - `wit/**`
  - `size-budget.json`
  - `.track/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `refuse`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & merge**
  - [x] Merge `origin/main` into `feat/companion-zstd`.
  - [x] Re-add `BRANCH.md` with allowed scope.
- [ ] **Lot 1 — Review-387 round-1 fixes**
  - [ ] B1: Raise `DEFAULT_MAX_WINDOW` to 128 MiB and drop dead `maxZstdWindowBytes` lookup.
  - [ ] Note 1: Ignore unused frame header bit 4 (RFC 8878 / host zstd v1.5.7).
  - [ ] Add regression tests for B1 and Note 1 while keeping PR <= 1,000 changed lines.
- [ ] **Lot 2 — Verification & handoff**
  - [ ] Build dist and confirm core wasm unchanged vs `origin/main`, size-gate green.
  - [ ] Run `node --test test/companion*.test.mjs packages/bash-companion/test/*.test.mjs`.
  - [ ] Remove `BRANCH.md` in the last commit and export bundle.
