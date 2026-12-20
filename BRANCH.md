# Feat: SZ-BC2 S7a — shell builtin dispatch

## Objective
Port shell builtin dispatch in the candidate `bc2` engine (slice S7a of `spec/lots/SZ-BC2.md` §6.2), reusing the native builtin services (`shopt`, `cd`, `shift`, `wait`, `dirs`/`pushd`/`popd`, `let`, `getopts`, `read`/`mapfile`/`readarray`, `declare`/`typeset`/`local`/`export`/`readonly` bare/listing forms, `type`, `command`, `builtin`, `help`, `set -o`/`+o`), respecting recursion limits, coverage order, and pre-effect compile-time rejection.

## Scope / Guardrails
- Scope limited to slice S7a (`spec/lots/SZ-BC2.md` §6.2, hard cap 900 changed lines, each commit ≤ 150 lines).
- Default build (`--no-default-features` / default features without `bc2`) stays byte-identical to `origin/main`.
- No AI/agent attribution anywhere. Zero Python. No `/tmp`. All new text in English.
- Clean-room: no reads of `tmp/refs` or `tmp/bench-engines` sources; oracle used strictly as black box via `tools/parity-record.mjs`.
- Work in `tmp/lane-clone`, deliver bundle `/home/antoinefa/src/bash/tmp/szbc2-s7a/tmp/lane.bundle` on `refs/heads/feat/szbc2-s7a`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `kernel/src/fiber/vm.rs` (`#[cfg(feature = "bc2")]` blocks only)
  - `kernel/src/fiber/type_builtin.rs` (`#[cfg(feature = "bc2")]` hook only)
  - `kernel/src/fiber/dispatch_builtins.rs` (`#[cfg(feature = "bc2")]` hook only)
  - `kernel/src/fiber/read_builtin.rs` (`#[cfg(feature = "bc2")]` hook only)
  - `test/szbc2-s5a.test.mjs` (update S5a rejection list for newly admitted S7a forms)
  - `test/szbc2-s7a.test.mjs`
  - `test/cases/szbc2-s7a/**`
  - `test/parity/szbc2-s7a.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- Review #348 r1:
  - B1: Restricted `decl_word` raw fallback to reject `-n`/`+n` (nameref) and unmodelled non-`-p` `export`/`readonly` flags pre-effect at compile time.
  - B2: Restored line- and column-preserving `bc2` hooks in `read_builtin.rs`, `dispatch_builtins.rs` and `type_builtin.rs` so the shipped default core is byte-identical to `origin/main`, and moved newly admitted S7a forms out of `test/szbc2-s5a.test.mjs` rejection list (keeping `declare -n x` rejected).

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm lane clone, shared targets, `BRANCH.md`, baseline release build and core gzip size.
  - [ ] Probe shipped behavior for every S7a builtin (especially `declare`/`typeset`/`export`/`readonly`, `type`, `command`, `builtin`, `help`, `read`/`mapfile`/`readarray`, `set -o`).
- [ ] **Lot 1 — S7a builtin dispatch (`bc2/builtins.rs` + minimal hooks)**
  - [ ] Add `kernel/src/fiber/bc2/builtins.rs` reusing native `run_builtin_io`, `exec_type`, `peel_wrappers`/`query_command`, `cmd_help::BUILTIN`.
  - [ ] Wire `compile.rs` admission and pre-effect compile-time rejection for unmodelled wrapper targets; wire `vm.rs` / `type_builtin.rs` / `dispatch_builtins.rs` `#[cfg(feature = "bc2")]` hooks.
  - [ ] Preserve coverage ordering, call-depth/recursion limits, and fuel invariance.
- [ ] **Lot 2 — Tests & oracle parity**
  - [ ] Rust unit tests in `kernel/src/fiber/bc2/s7a_tests.rs`.
  - [ ] Differential tests in `test/szbc2-s7a.test.mjs` (shipped vs candidate at fuel 1/7/4096/max).
  - [ ] Oracle cases & snapshots in `test/cases/szbc2-s7a/` and `test/parity/szbc2-s7a.test.mjs`.
- [ ] **Lot 3 — Final validation**
  - [ ] `cargo test -p sentropic-bash-kernel --lib` (default & `--features test-commands` & `--features bc2`).
  - [ ] Release build `node tools/build.mjs`, `node --test test/l1b-kernel.test.mjs test/l2-limits.test.mjs test/l2-slices.test.mjs test/size-gate.test.mjs` (Wait: prompt specifies `test/l1b-exec.test.mjs test/l2.test.mjs test/size-gate.test.mjs` plus parity tests — run those exact ones!).
  - [ ] Verify default wasm byte-identical and record core gzip & R4 delta in `tmp/REPORT.md`.
  - [ ] Bundle `tmp/lane.bundle` and remove `tmp/lane-clone`.
