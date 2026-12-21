# Fix: Deflake linear-time lookahead scaling test in test/l3-caps.test.mjs

## Objective
Make the linearity assertion in `test/l3-caps.test.mjs` ("linear-time lookahead in dparen, arith_subst, brace, extglob, and subscript scans (work-bounded and linear scaling in Wasm)") deterministic by measuring the kernel work counter (via binary search on `maxWorkUnits`) for N and 4N, and strengthening any remaining wall-clock check against CI runner noise.

## Scope / Guardrails
- Scope limited to `test/l3-caps.test.mjs` (plus a kernel fix only if a real non-linearity is confirmed).
- Branch work in `tmp/lane-clone` on `fix/deflake-linear`, delivered as `tmp/lane.bundle`.
- Atomic commits <= 150 changed lines; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `test/l3-caps.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/syntax/**` (only if a real non-linearity is reproduced)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Clone into `tmp/lane-clone`, symlink shared cargo target, confirm branch `fix/deflake-linear`.
  - [ ] Build wasm and measure exact work units and wall-clock timings for N and 4N across all 5 families.
- [ ] **Lot 1 — Deflake linearity test**
  - [ ] Replace noise-prone millisecond ratio check with deterministic kernel work-counter scaling assertion for N vs 4N (keep existing work-bounded and work-charge assertions intact).
  - [ ] Keep any timing check noise-resistant (minimum of several runs, sizes taking >= 20ms, generous ratio) or absolute cap only.
  - [ ] Verify `node --test test/l3-caps.test.mjs` passes 20 consecutive runs.
- [ ] **Lot 2 — Final validation**
  - [ ] Record size delta and R4 delta in `tmp/REPORT.md`.
  - [ ] Remove `BRANCH.md` in the final commit and write/verify `tmp/lane.bundle`.
