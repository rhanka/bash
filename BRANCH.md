# Perf: strip dead panic data from exact relocations (wave 1, T2)

## Objective
Remove the panic messages and `core::panic::Location` records of the shipped core. The proof uses only the
relocations written by `rust-lld --emit-relocs`; no data is recognized by its shape.

## Scope / Guardrails
- Scope limited to one post-link tool, its unit tests and its hook in `tools/build.mjs`.
- No change to the kernel sources, the stack size, the size budget, Track or the Binaryen flags.
- Zero Python, no new dependency. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `tools/strip-panic-relocs.mjs`
  - `test/strip-panic-relocs.test.mjs`
  - `tools/build.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `tools/components.json` (owned by `w1-a1-dealign`)
  - `size-budget.json`
  - `.track/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- None.

## Plan / Todo (lot-based)
- [x] **Lot 1 — Tool, unit tests and build hook**
- [x] **Lot 2 — Measures, parity and engine suites**
- [ ] **Lot 3 — Owner sign-off**; remove `BRANCH.md` in the last commit before merge.
