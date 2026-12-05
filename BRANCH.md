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
  (B_cold 58,000, B_total 82,000, T 113,000 since the owner decision 05/12, M1 25 ms) are never relaxed.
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
- BR7a-EX6 (owner decision 05/12: T 110,000 -> 113,000 for L7a part 3 journal/compact; startup budgets
  unchanged). Paths: `tools/measure-l2.mjs`, `test/measure-l2.test.mjs`, `spec/SPEC_EVOL_BASH_SANDBOX.md`,
  `spec/lots/L7a.md`, `spec/lots/L12.md`, `plan/reports/GATE_L2.md`. Reason: record the new T bound
  wherever T is defined, report the numbers, and make `test/measure-l2` assert the JS byte budgets on the
  built tree so a T overrun fails `make check`. Impact: T only; B_cold, Z_cold, B_total, Z_total, M1 and
  the agent budgets are unchanged. Rollback: revert these commits (T back to 110,000).
- agent: `resolved` by BR7a-EX6 (was `blocked`) — Gate L2 T. After all trims T is 110,775 against 110,000 (+775 B); B_cold 57,981
  (19 B left), B_total 81,669 (331 B left). The journal and compaction code adds about 3.3 KB to the lazy
  chunk and the lazy-file driver about 0.6 KB; T had 3,901 B of room at the branch base. Options for the
  conductor or owner: (a) rebudget T (for example 111,000); (b) drop the `AbortSignal.any` fallback in
  `serve-custom.js` (about 350 B, not enough alone); (c) cut spec features (directory times, staging of
  entries under a link, healthy shared-store rebind: about 400 B together); (d) ship the journal as a
  separately measured entry (package exports change). No budget was relaxed.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline**: worktree from `main` `a68bfd3`; B_cold 57,943, B_total 76,993, T 106,099.
- [x] **Lot 1 — Cold-path room**: the read-only redirect check moves into the host fs-batch path (lazy chunk).
- [x] **Lot 2 — H5 lazy driver (spec 5.4.4)**: `lazy-file` served from the lazy chunk; a stub on a kernel
  volume behind a host mount is published there and the request is retried.
- [x] **Lot 3 — H11-H13 journal (spec 5.6.1-5.6.2)**: `journal` option, host checkpoint per volume, shell
  checkpoint, ENOSPC refusal record.
- [x] **Lot 4 — H14 `bash.compact()` (spec 5.6.3)**: healthy rebuild and journal recovery after a trap.
- [ ] **Lot 5 — Part 2 leftovers**: not done, no byte room (see Blocked). A lazy provider returning an
  ArrayBuffer keeps ENOSPC: spec 5.4.3 lists strings and `Uint8Array` only.
- [ ] **Lot N — Final validation**: `make check` green (798 pass, 0 fail, 39 skip, 9 todo); `measure-l2`:
  B_cold 57,981, B_total 81,669, T 110,775 (over 110,000), M1 24.0 ms. Blocked on T.
