# Feat: SZ-BC2 S6b — nested argv, custom commands and timeout in bc2

## Objective
Slice S6b of [spec/lots/SZ-BC2.md](spec/lots/SZ-BC2.md) §6.2 (hard cap 900 lines): drive `Frame::Nested`
(nested argv via `CmdPoll::Request`), host-registered custom commands and `timeout` (deadline expiration
and incremental pipe flush) in the `bc2` candidate engine, forcing a yield at each pending effect and
matching shipped and just-bash 3.6.0 across fuels 1/7/4096/max.

## Scope / Guardrails
- Scope limited to `bc2` nested argv, custom command dispatch and timeout handling plus tests/oracle.
- Default (non-`bc2`) release build must remain byte-identical to base.
- Zero Python. All new text in English. No AI/agent attribution.
- Commits <= 150 changed lines each (excluding merge commits and generated snapshots).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/nested.rs`
  - `kernel/src/fiber/bc2/compile.rs`
  - `kernel/src/fiber/bc2/dispatch.rs`
  - `kernel/src/fiber/bc2/tests.rs`
  - `kernel/src/fiber/bc2/s6b_tests.rs`
  - `kernel/src/fiber/vm.rs`
  - `test/szbc2.test.mjs`
  - `test/szbc2-s6b.test.mjs`
  - `test/cases/szbc2-s6b/**`
  - `test/parity/szbc2-s6b.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths**:
  - `kernel/src/fiber/vm.rs` (only `#[cfg(feature = "bc2")]` bridge hook and `bc_spent()` yield guard)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- None.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm shared cargo target symlinks and baseline core gzip / R4 count.
- [ ] **Lot 1 — Candidate nested argv, custom commands, and timeout**
  - [ ] Add `kernel/src/fiber/bc2/nested.rs` bridging `Frame::Nested` (`N_INIT`..`N_EXPIRED`) and nested `bc2` scripts.
  - [ ] Wire `bc_nested` into `bc2/dispatch.rs`, `bc2.rs`, `vm.rs` (`#[cfg(feature = "bc2")]`), and admit `env`/`timeout`/`xargs`/`time` in `bc2/compile.rs`.
- [ ] **Lot 2 — Differential & oracle tests**
  - [ ] Add `kernel/src/fiber/bc2/s6b_tests.rs` and `test/szbc2-s6b.test.mjs` (fuels 1/7/4096/max, forced yields, cancel, stale epoch, bad reply, fuzz).
  - [ ] Record `test/cases/szbc2-s6b/*.snap.json` with `tools/parity-record.mjs` and add `test/parity/szbc2-s6b.test.mjs`.
  - [ ] Update admitted rows in `kernel/src/fiber/bc2/tests.rs` and `test/szbc2.test.mjs`.
- [ ] **Lot 3 — Final validation**
  - [ ] Run `cargo test -p sentropic-bash-kernel --lib` (with and without `--features test-commands`), `node tools/build.mjs`, `test/l1b-exec.test.mjs`, `test/l2.test.mjs`, `test/size-gate.test.mjs`, and S6b parity/differential suites.
  - [ ] Report core gzip delta and R4 delta in `tmp/REPORT.md`; deliver `tmp/lane.bundle`.
