# Fix: Restore merge-train integration behavior

## Objective

Restore the L1b kernel and LA1 shell integration checks on train/parity-1-pr while preserving the merged parity behavior.

## Scope / Guardrails

- Work in the local lane clone, commit atomically, and deliver a fast-forward bundle.
- Use release builds, the shared targets, and the clean-room sources specified by the lane brief.
- Keep code, comments, commits, and reports in English.

## Branch Scope Boundaries

- **Allowed Paths**
  - `kernel/src/fs.rs`
  - `kernel/src/shell.rs`
  - `BRANCH.md`
  - `kernel/src/fiber/**`
  - `kernel/src/cmd/**`
  - `host/core/**`
  - `test/l1b-kernel.test.mjs`
  - `test/la1-shell.test.mjs`
  - `test/cases/train1-fix/**`
  - `test/parity/train1-fix.test.mjs`
- **Forbidden Paths**
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `tools/size-gate.mjs`, `.track/**`
- **Conditional Paths**
  - `DIVERGENCES.md` and `test/parity/exclusions.json` only for a verified oracle divergence.
- **Exception process**
  - Record the rationale, impact, and rollback in the feedback loop before touching a conditional path.

## Feedback Loop

- Record attribution, test evidence, and size measurements in the lane report.

## Plan / Todo

- [ ] **Lot 0 — Baseline** Reproduce the three regressions and measure gzip size and R4.
- [ ] **Lot 1 — Integration fixes** Attribute the failures and restore both existing and merged behavior.
- [ ] **Lot 2 — Final validation** Build, run the scoped Node and kernel Rust tests, and verify the bundle.
