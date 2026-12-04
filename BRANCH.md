# Feature: L7a VFS completion (part 1, kernel side)

## Objective
Complete the kernel virtual filesystem of lot L7a (`spec/lots/L7a.md`): all 21 `fs-op` variants in
`kernel::fs::Vfs`, mount-local symlinks, copy-on-write hard links, lazy stubs, `mount_vfs`, dirty tracking,
the WIT adapter alignment, the resumable `VfsAccess` helper, the `__vfs` test command and the parity adapter.

## Scope / Guardrails
- Part 1 is kernel side only. Host increments (spec §4.4, §5.3-§5.6 host parts) come in part 2, after the
  `perf/gate-l2-restore` lane reshapes the cold JS path.
- Make-only workflow; branch work in worktree `tmp/l7a`.
- No AI/agent attribution (hook + CI). Zero Python. All new text in English.
- Each commit changes 150 lines or fewer (this file excepted).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fs.rs`
  - `kernel/src/glue/adapt.rs`
  - `kernel/src/limits.rs` (index constants and unit-test assertions only)
  - `kernel/src/shell.rs`
  - `kernel/src/cmd/mod.rs`
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/vm.rs` (`stat_lookup` only)
  - `kernel/src/fiber/testcmd.rs`
  - `harness/parity/l7a-adapter.mjs`
  - `test/cases/l7a/*.case.json`
  - `test/l7a-*.test.mjs`
  - `test/l7c-shared-fs.test.mjs` (exception `BR7a-EX1`)
  - `test/l1b-kernel.test.mjs` (exception `BR7a-EX2`)
  - `test/abi/differential.test.mjs`, `test/transpile.test.mjs` (exception `BR7a-EX3`)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `wit/**`, `Cargo.toml`, `Cargo.lock`, `kernel/Cargo.toml`, `kernel/src/mem/**`, `tools/**`, `host/node/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `host/core/fs.js`, `host/core/bytes.js` and other cold-path host JS (part 2 only)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- `BR7a-EX1` (attention): `test/l7c-shared-fs.test.mjs` asserted the L2-slice stubs (`unsupported` for
  the 12 ops L7a implements, idempotent re-runs of mutating ops). Reason: the kernel now implements them.
  Impact: expectations only (new result codes; the 21 batched results equal direct ops on a twin volume).
  Rollback: revert the test hunk together with the kernel commits.
- `BR7a-EX2` (attention): `test/l1b-kernel.test.mjs` gate 18 asserted the same stubs, and a heap-layout
  calibration (`/fill2` size) shifted with the new volume metadata. Impact: expectations and one fill size
  (130,000 -> 147,457 B, the measured smallest that holds; window 147,457..163,840 B against 98,305..163,840 B on the base; the assertion that the 32 KiB tail cannot grow is unchanged). Rollback: revert the hunk.
- `BR7a-EX3` (attention): `test/abi/differential.test.mjs` and `test/transpile.test.mjs` expected
  `mount-vfs` at `/` to be `unsupported`; it is now refused as `invalid` (spec 4.1, root rejection).
  Impact: one expected code each. Rollback: revert the two lines.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Worktree `tmp/l7a` on `feat/l7a-vfs` from `main` `fb4535f`; baseline `make build` green.
- [x] **Lot 1 — Kernel `Vfs` (spec §4.1, §5.1, §5.2)**
  - [x] Symlink kind, `dev`, full `Op`/`Ok_` set, lexical and symlink resolution.
  - [x] Symlink, read-link, real-path, hard links with shared bodies and copy-on-write.
  - [x] Create-exclusive, chmod, utimes, copy, rename, read-dir-plus, walk, lazy stubs.
  - [x] `mount_vfs`, dirty tracking.
- [x] **Lot 2 — Adapter alignment (spec §4.2)**
- [x] **Lot 3 — `VfsAccess` helper and `__vfs` (spec §4.3, §6.1)**
- [x] **Lot 4 — Parity adapter and oracle cases (spec §6.2, §7)**: 18/29 on the kernel target; 11 pending part 2.
- [x] **Lot N — Final validation**
  - [x] `make check` (727 tests, 0 fail, 20 todo)
