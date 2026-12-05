# Feature: L7a VFS completion (part 2, host side)

## Objective
Complete the host side of lot L7a (`spec/lots/L7a.md`) on top of the merged kernel part (PR #43): the
`BufferEncoding` modes, `InMemoryFsOptions.maxTotalBytes`, the complete public `InMemoryFs` (links, copy,
move, lazy providers, identity), the `MountableFs` router and its `Bash` integration, and the public
targets of the parity adapter, so the L7a oracle replays 29/29 with no pending case.

## Scope / Guardrails
- Host side of L7a only; the kernel `Vfs` gains one private core export for `maxTotalBytes`.
- Owner decisions: Model B (path/object mount-local), V15 the only divergence; strict parity elsewhere.
- Lane rule L7a §1: asynchronous `MountableFs` operations, lazy-file materialization and any journal or
  `compact()` code live in modules imported only by `host/core/ext.js` (lazy chunk). Never relax a budget.
- Branch work in worktree `tmp/l7a-2`. No AI/agent attribution (hook + CI). Zero Python. English only.
- Each commit changes 150 lines or fewer (this file excepted).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/glue/adapt.rs`, `kernel/src/fs.rs`
  - `host/core/bytes.js`, `host/core/fs.js`, `host/core/mountable-fs.js`, `host/core/vfs-ext.js`
  - `host/core/ext.js`, `host/core/facade.js`, `host/core/driver.js`, `host/core/fs-batch.js`
  - `host/core/membrane.js`, `host/core/snapshot.js`, `host/core/abi/binding.js`
  - `host/index.js`, `host/browser.js`, `types/core.d.ts`
  - `harness/parity/l7a-adapter.mjs`, `test/l7a-*.test.mjs`, `test/pack.test.mjs`
  - `test/l1b-kernel.test.mjs` (gate 18: the former ENOSYS stubs now work), `test/fixtures/host-disk-child.mjs`
    (gate 17: the ESM loader reading the package's own lazy chunk is not guest disk access)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `packages/bash-jco/package.json`
  - `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `wit/**`, `Cargo.toml`, `Cargo.lock`, `kernel/Cargo.toml`, `kernel/src/mem/**`, `host/node/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `tools/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- conductor: `acknowledge` — `maxTotalBytes` travels through a private core export
  `__vfs_content_cap(u64)` set before `vfs.create`; the WIT stays frozen.
- BR7a-EX4 (`tools/build.mjs`, `tools/abi-check.mjs`): the jco adapter must set the cap before
  `Vfs.create`, and the ABI check must allow the new private export (conductor decision). Impact: two
  generated-adapter lines and one allowlist row. Rollback: revert the two hunks with the export.
- `host/core/abi/binding.js` is the default binding counterpart of the same decision.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline**: worktree from `main` `d897ef0`; build green; B_cold 57,646, B_total 71,184.
- [ ] **Lot 1 — Encodings (spec §5.3)**: case 001.
- [ ] **Lot 2 — `maxTotalBytes` (spec §5.2.2)**: private export, binding, validation; cases 010, 017;
  a bash redirect that hits the cap gets ENOSPC.
- [ ] **Lot 3 — Public `InMemoryFs` (spec §4.4, §5.1, §5.4)**: all methods, lazy providers, identity.
- [ ] **Lot 4 — `MountableFs` (spec §5.5)**: router, exports, types; cases 018-020, 025.
- [ ] **Lot 5 — `Bash` targets (spec §6.2)**: cases 021-024.
- [ ] **Lot N — Final validation**: `make check`, `node tools/measure-l2.mjs`.
