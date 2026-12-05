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
- agent: `resolved` by BR7a-EX6 (was `blocked`) — Gate L2 T. After all trims T is 110,775: over the old
  110,000 bound (+775 B), within the 05/12 bound of 113,000 (+2,225 B left). B_cold 57,981 (19 B left),
  B_total 81,669 (331 B left). No budget other than T moved.
- Partial items (`partial` / `not covered`, no new divergence claimed):
  - `bash.compact()` does not preserve symlink mtimes (no utimes op on a link), the mode set by chmod on a
    lazy stub, or identity numbering: inode numbers are reassigned by the rebuild.
  - The kernel io readers (`cat`, `<` redirection) do not materialize lazy stubs; only the `VfsAccess`
    path emits `lazy-file`.
  - Part 2 leftovers not done: the base64/latin1 quota preflight in `writeFileSync`, the ENOSPC message
    text ("byte limit exceeded (<cap> bytes)") and the NUL-path message text. A lazy provider returning an
    `ArrayBuffer` keeps ENOSPC: spec 5.4.3 lists strings and `Uint8Array` only.

- Review fix (PR #50, Opus review BLOCKER): `compact()` now runs under the volume lock. The cold facade
  counts in-flight async execs per shell (`B.n`, woken through `B.w`), chains `compact()` behind the shell
  setup (`B.seeded`) and refuses `execSync` while a setup or compaction is pending. The lazy compaction locks
  every shell on the volume, serializes compactions per volume, prepares the fresh store, waits until no exec
  of the store is in flight, then snapshots and swaps without awaiting. Calling `compact()` from a custom
  command on the same store deadlocks (documented in the types, `not covered`).
- Journal memory (`partial`, documented): the host checkpoint holds a full copy of the volume, so a journaled
  volume can use up to twice its byte cap; every modified file is copied whole at each checkpoint.
- BR7a-EX7 (owner decision 05/12: B_total 82,000 -> 83,000 for the L7a part 3 compact lock; startup budgets unchanged). Same paths and rollback as BR7a-EX6, for `B_total` only. The
  `AbortSignal.any` fallback stays.
- agent: `resolved` by BR7a-EX7 (was `blocked`) — Gate L2 B_total after the review fix: 82,117 against 82,000 (+117 B). B_cold 57,958
  (42 B left), T 111,223 (<= 113,000). Savings already taken: shared lazy-key helper, default sort, a
  single `#file` helper for `readFile`/`writeFile`, the `later` setup chain. Options: (a) owner rebudget
  B_total (for example 82,500); (b) drop the `AbortSignal.any` fallback in `serve-custom.js` (about 350 B;
  Node >= 22.12 has it, the browser floor is not documented); (c) cut spec features (directory times or
  staging under a link, about 100-200 B each). No budget was relaxed.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline**: worktree from `main` `a68bfd3`; B_cold 57,943, B_total 76,993, T 106,099.
- [x] **Lot 1 — Cold-path room**: the read-only redirect check moves into the host fs-batch path (lazy chunk).
- [x] **Lot 2 — H5 lazy driver (spec 5.4.4)**: `lazy-file` served from the lazy chunk; a stub on a kernel
  volume behind a host mount is published there and the request is retried.
- [x] **Lot 3 — H11-H13 journal (spec 5.6.1-5.6.2)**: `journal` option, host checkpoint per volume, shell
  checkpoint, ENOSPC refusal record.
- [x] **Lot 4 — H14 `bash.compact()` (spec 5.6.3)**: healthy rebuild and journal recovery after a trap.
- [ ] **Lot 5 — Part 2 leftovers**: not done (see Partial items).
- [x] **Lot 6 — BR7a-EX6**: T budget raised to 113,000 in tools, tests and specs; `test/measure-l2` asserts
  the five JS byte budgets on the built tree; `plan/reports/GATE_L2.md` carries the part 3 numbers.
- [x] **Lot 7 — Review fix (PR #50)**: `compact()` under the volume lock, repro test, types, pack test.
- [x] **Lot N — Final validation** (after merging `main` `27da574`): `measure-l2` Go: B_cold 57,958,
  Z_cold 23,511, B_total 82,117 (<= 83,000), Z_total 41,864, T 111,223 (<= 113,000), M1 23.66 ms
  (p95 25.31); `test/measure-l2` 10/10, 0 skipped.
