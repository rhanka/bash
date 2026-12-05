# Feature: L7a VFS completion (part 3, journal and lazy driver)

## Objective
Finish lot L7a (`spec/lots/L7a.md`) after part 2 (PR #48): the driver `lazy-file` host request and lazy
materialization behind `serveKernelVolume` (spec 5.4), dirty tracking on the host, `BashOptions.journal`,
`bash.compact()` and the journal rebuild after a trap (spec 5.6), plus cheap part 2 leftovers.

## Scope / Guardrails
- Owner decisions: Model B, V15 the only divergence; strict just-bash parity elsewhere. No new divergence.
- The WIT `sentropic:bash@0.1.0-draft` stays frozen. A new kernel channel is a private core export.
- Lane rule L7a §1: journal, compaction, dirty-drain and lazy-driver code live in modules imported only by
  `host/core/ext.js` (lazy chunk). A public method on a cold class is a one-line stub. Gate L2 budgets
  (B_cold 58,000, B_total 82,000, T 110,000, M1 25 ms) are never relaxed.
- Branch work in worktree `tmp/l7a-3`. No AI/agent attribution (hook + CI). Zero Python. English only.
- Each commit changes 150 lines or fewer (this file excepted).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs`, `kernel/src/fs.rs`, `kernel/src/glue/adapt.rs`, `kernel/src/fiber/testcmd.rs`
  - `host/core/driver.js`, `host/core/facade.js`, `host/core/fs.js`, `host/core/fs-batch.js`
  - `host/core/snapshot.js`, `host/core/ext.js`, `host/core/vfs-ext.js`, `host/core/journal.js` (new, imported
    only by `ext.js`), `host/core/serve-custom.js`, `host/core/errors.js`
  - `types/core.d.ts`
  - `test/l7a-*.test.mjs`, `test/pack.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `packages/bash-jco/package.json`
  - `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `wit/**`, `Cargo.toml`, `Cargo.lock`, `kernel/Cargo.toml`, `kernel/src/mem/**`, `host/node/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `tools/**`, `host/core/abi/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- `host/core/journal.js` is a new lazy module; spec 5.6.3 names `vfs-ext.js`. Both are flattened into the
  same shipped `dist/js/core/ext.js`, so the shipped file list does not change.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline**: worktree from `main` `a68bfd3`; B_cold 57,943, B_total 76,993, T 106,099.
- [ ] **Lot 1 — Cold-path room**: the read-only redirect check moves into the host fs-batch path (lazy chunk).
- [ ] **Lot 2 — H5 lazy driver (spec 5.4.4)**: `lazy-file` served from the lazy chunk; a stub on a kernel
  volume behind a host mount is published there and the request is retried.
- [ ] **Lot 3 — H11-H13 journal (spec 5.6.1-5.6.2)**: `journal` option, host checkpoint per volume, shell
  checkpoint, ENOSPC refusal record.
- [ ] **Lot 4 — H14 `bash.compact()` (spec 5.6.3)**: healthy rebuild and journal recovery after a trap.
- [ ] **Lot 5 — Part 2 leftovers**: only the cheap ones.
- [ ] **Lot N — Final validation**: `make check`, `node tools/measure-l2.mjs`.
